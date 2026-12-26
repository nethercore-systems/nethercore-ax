//! Tick outputs are replaceable until GGRS confirms them. No playback cursor,
//! device or copy of a sample belongs to an interpreter image.
use super::{Fault, Frame, Game};
use crate::cartridge::{Rom, budget::OwnedReservation};

#[derive(Clone, Copy, Debug)]
pub enum Sound {
    Music {
        id: u32,
        stream: Option<usize>,
        gain: f32,
        looping: bool,
        seek: Option<u32>,
        fade: u32,
    },
    Listener {
        slot: u8,
        position: [f32; 3],
        right: [f32; 3],
    },
    Voice {
        id: u32,
        sample: usize,
        looping: bool,
        gain: f32,
        listener_gain: [f32; crate::input::MAX_SLOTS],
        pitch: f64,
        pan: f32,
        source: Option<([f32; 3], f64)>,
    },
}

impl Sound {
    // Private rows from the trusted update wrapper. Each read consumes a
    // native unit, in addition to the Luau work building the row.
    pub(super) const FIELDS: usize = 10;
    const PER_TICK: usize = Game::UPDATE_WORK as usize / (Self::FIELDS + 1);

    pub(super) fn from_row(slots: usize, read: impl Fn(usize) -> f64) -> Self {
        let row: [f64; Self::FIELDS] = std::array::from_fn(&read);
        if row[0] == 0. {
            let [_, slot, x, y, z, rx, ry, rz, ..] = row;
            Self::Listener {
                slot: slot as u8,
                position: [x as f32, y as f32, z as f32],
                right: [rx as f32, ry as f32, rz as f32],
            }
        } else if row[0] == 3. {
            let [_, id, asset, gain, looping, seek, fade, ..] = row;
            Self::Music {
                id: id as u32,
                stream: (asset as usize).checked_sub(1),
                gain: gain as f32,
                looping: looping != 0.,
                seek: (seek >= 0.).then_some(seek as u32),
                fade: fade as u32,
            }
        } else {
            let [kind, id, asset, gain, pitch, pan, x, y, z, distance] = row;
            let mut listener_gain = [1.; crate::input::MAX_SLOTS];
            for (i, factor) in listener_gain.iter_mut().take(slots).enumerate() {
                *factor = read(Self::FIELDS + i) as f32;
            }
            Self::Voice {
                id: id as u32,
                sample: asset as usize,
                looping: kind == 2.,
                gain: gain as f32,
                listener_gain,
                pitch,
                pan: pan as f32,
                source: (distance > 0.).then_some(([x as f32, y as f32, z as f32], distance)),
            }
        }
    }
}

/// One newly confirmed tick, including rests. Lag counts already simulated
/// ticks after this one, independent of presentation and hardware latency.
pub struct AudioTick<'a> {
    pub tick: Frame,
    pub lag: Frame,
    pub sounds: &'a [Sound],
    pub pending: usize,
}

pub(super) const WINDOW: usize = crate::MAX_PREDICTION + 1;

// A rollback batch must replay through the old forward boundary before
// publication. Each repeated update overwrites its own row, including rests.
// Retain row capacity across turns instead of allocating a new tape per tick.
pub(super) struct Pending {
    rows: [Vec<Sound>; WINDOW],
    work: Option<OwnedReservation>,
}

impl Pending {
    pub fn new(rom: Option<&Rom<'_>>) -> Result<Self, Fault> {
        let work = rom
            .filter(|r| r.has_audio())
            .map(|r| {
                r.budgets
                    .hold_temporary(WINDOW * Sound::PER_TICK * size_of::<Sound>())
            })
            .transpose()
            .map_err(|_| Fault::Host("audio history budget".into()))?;
        Ok(Self {
            rows: Default::default(),
            work,
        })
    }

    pub fn begin(&mut self, tick: Frame, confirmed: Frame) -> Result<&mut Vec<Sound>, Fault> {
        let row = &mut self.rows[tick as usize % WINDOW];
        if self.work.is_some() && tick - confirmed > WINDOW as Frame {
            return Err("unconfirmed audio outside the input window".into());
        }
        row.clear();
        Ok(row)
    }

    pub fn confirm(
        &mut self,
        tick: Frame,
        forward: Frame,
        present: &mut impl FnMut(AudioTick<'_>),
    ) {
        let row = &mut self.rows[tick as usize % WINDOW];
        present(AudioTick {
            tick,
            lag: forward - 1 - tick,
            sounds: row,
            pending: (forward - tick) as usize,
        });
        row.clear();
    }
}
