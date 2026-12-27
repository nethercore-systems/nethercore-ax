//! Nonblocking timestamp pair shared by the live monitor and fixed renderer checks.
use super::{Completion, map_readback, surface, w};

pub(super) struct Timer {
    set: w::QuerySet,
    resolve: w::Buffer,
    read: w::Buffer,
    pending: Option<Completion>,
    period: f64,
}

impl Timer {
    pub(super) fn new(device: &w::Device, queue: &w::Queue) -> Option<Self> {
        if !device
            .features()
            .contains(w::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        {
            return None;
        }
        let buffer = |usage| {
            device.create_buffer(&w::BufferDescriptor {
                label: Some("Performance monitor"),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        surface::allocate(device, || Self {
            set: device.create_query_set(&w::QuerySetDescriptor {
                label: Some("Game rendering"),
                ty: w::QueryType::Timestamp,
                count: 2,
            }),
            resolve: buffer(w::BufferUsages::QUERY_RESOLVE | w::BufferUsages::COPY_SRC),
            read: buffer(w::BufferUsages::MAP_READ | w::BufferUsages::COPY_DST),
            pending: None,
            period: queue.get_timestamp_period().into(),
        })
        .ok()
    }

    pub(super) fn begin(&self, encoder: &mut w::CommandEncoder) -> bool {
        if self.pending.is_some() {
            return false;
        }
        encoder.write_timestamp(&self.set, 0);
        true
    }

    pub(super) fn resolve(&self, encoder: &mut w::CommandEncoder) {
        encoder.write_timestamp(&self.set, 1);
        encoder.resolve_query_set(&self.set, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, 16);
    }

    pub(super) fn submitted(&mut self) {
        self.pending = Some(map_readback(&self.read));
    }

    pub(super) fn collect(&mut self) -> Option<f64> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Ok(Ok(())) => (),
            _ => {
                self.pending = None;
                return None;
            }
        }
        self.pending = None;
        let ticks = self
            .read
            .slice(..)
            .get_mapped_range()
            .ok()
            .and_then(|data| {
                let start = u64::from_le_bytes(data[..8].try_into().unwrap());
                u64::from_le_bytes(data[8..16].try_into().unwrap()).checked_sub(start)
            });
        self.read.unmap();
        ticks
            .filter(|t| *t != 0)
            .map(|t| t as f64 * self.period * 1e-6)
    }
}
