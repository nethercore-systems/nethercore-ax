//! Offsets into validated animation bytes. Group by clip once so neither
//! draw nor the renderer needs to walk the channels of an inactive clip.
use super::{ALLOCATION, Artwork, Budgets, RomError, resident_error};
use crate::cartridge::{Skin, budget::OwnedReservation, model::Model};
use std::rc::Rc;

pub(crate) struct Animations {
    assets: Vec<Tracks>,
    _directory: OwnedReservation,
}

pub(crate) struct Tracks {
    first: usize,
    pub joints: Vec<u32>,
    ends: Vec<u32>,
    channels: Vec<Channel>,
    _rows: OwnedReservation,
    _tracks: OwnedReservation,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Channel {
    pub target: u32,
    pub offset: u32,
}

impl Tracks {
    pub(in crate::cartridge) fn storage(joints: usize, clips: usize, channels: usize) -> usize {
        if clips == 0 {
            return 0;
        }
        size_of::<Self>() + (joints + clips) * size_of::<u32>() + channels * size_of::<Channel>()
    }

    pub fn clip(&self, index: usize) -> &[Channel] {
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        &self.channels[start as usize..self.ends[index] as usize]
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Rig(Skin<'a>),
    Rigid(Model<'a>),
}

impl Source<'_> {
    fn visit(self, joints: &mut [u32], mut channel: impl FnMut(usize, Channel)) {
        let record = |slot, target, offset| channel(slot, Channel { target, offset });
        match self {
            Self::Rig(skin) => skin.visit_tracks(joints, record),
            Self::Rigid(model) => model.visit_tracks(record),
        }
    }
}

fn array<T: Default + Copy>(n: usize) -> Result<Vec<T>, RomError> {
    let mut data = Vec::new();
    data.try_reserve_exact(n).map_err(|_| ALLOCATION)?;
    data.resize(n, T::default());
    Ok(data)
}

impl Animations {
    pub(super) fn bytes(&self) -> usize {
        self.assets
            .iter()
            .map(|a| Tracks::storage(a.joints.len(), a.ends.len(), a.channels.len()))
            .sum()
    }

    pub(super) fn prepare(art: &Artwork, budgets: &Budgets) -> Result<Option<Rc<Self>>, RomError> {
        if art.skins.is_none() && art.models.is_none() {
            return Ok(None);
        }
        let animated = || {
            art.declarations().filter_map(|(first, mesh, model)| {
                if let Some(skin) = mesh.skin.filter(|s| s.clip_count() != 0) {
                    Some((
                        first,
                        Source::Rig(skin),
                        skin.joint_count(),
                        skin.clip_count(),
                    ))
                } else {
                    let m = model.filter(|m| m.clip_count != 0)?;
                    Some((first, Source::Rigid(m), 0, m.clip_count))
                }
            })
        };
        let count = animated().count();
        if count == 0 {
            return Ok(None);
        }
        let reserve = |bytes| budgets.hold_resident(bytes).map_err(resident_error);
        let directory = reserve(count * size_of::<Tracks>())?;
        let mut assets = Vec::new();
        assets.try_reserve_exact(count).map_err(|_| ALLOCATION)?;
        for (first, source, nodes, clips) in animated() {
            let rows = reserve((nodes + clips) * size_of::<u32>())?;
            let mut joints = array(nodes)?;
            let mut ends = array::<u32>(clips)?;
            // Count into each bucket, then let its insertion cursor become
            // the exclusive end. Within a clip, parent-first order survives.
            source.visit(&mut joints, |slot, _| ends[slot] += 1);
            let mut total = 0;
            for n in &mut ends {
                total += std::mem::replace(n, total);
            }
            let tracks = reserve(total as usize * size_of::<Channel>())?;
            let mut channels = array(total as usize)?;
            source.visit(&mut joints, |slot, channel| {
                channels[ends[slot] as usize] = channel;
                ends[slot] += 1;
            });
            assets.push(Tracks {
                first,
                joints,
                ends,
                channels,
                _rows: rows,
                _tracks: tracks,
            });
        }
        Ok(Some(Rc::new(Self {
            assets,
            _directory: directory,
        })))
    }

    pub(super) fn get(&self, first: usize) -> Option<&Tracks> {
        let i = self.assets.binary_search_by_key(&first, |s| s.first).ok()?;
        Some(&self.assets[i])
    }
}
