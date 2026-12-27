//! System picks local profiles for standalone play and private rooms.
//! Game receives ordered values, never this mapping, path or writer.
use super::{Cartridge, Result, library};
use ax_core::{input::MAX_SLOTS, save_slot::LocalSaveBindings};
use mlua::Table;
use std::path::Path;
use store::{DAMAGED, Record, Revision, STALE, Store, UNAVAILABLE};

mod store;
mod writer;
pub(crate) use writer::{Sink, Warning};

fn defaults() -> [u8; MAX_SLOTS] {
    std::array::from_fn(|i| (i + 1) as u8)
}

#[derive(Default)]
pub(crate) struct Progress {
    store: Option<Store>,
    order: [u8; MAX_SLOTS],
    mapping: Revision,
    mapping_error: Option<&'static str>,
    records: Vec<Result<(Revision, bool)>>,
    choices: Vec<(String, Revision, String)>,
    first: usize,
    worker: Option<writer::Worker>,
    pub warning: Warning,
}

impl Progress {
    pub fn open(base: Option<&Path>) -> Self {
        let store = base
            .and_then(|dir| library::Library::folder(dir, "Progress"))
            .map(|root| Store {
                root,
                build: String::new(),
            });
        Self {
            store,
            order: defaults(),
            ..Default::default()
        }
    }

    pub fn select(&mut self, digest: &[u8; 32]) {
        self.order = defaults();
        self.records.clear();
        self.choices.clear();
        if let Some(store) = &mut self.store {
            store.build = crate::files::hex(digest);
        }
        self.warning = Default::default();
        self.mapping_error = self.load_order().err();
    }

    fn load_order(&mut self) -> Result<()> {
        let record = self.store.as_ref().ok_or(UNAVAILABLE)?.read(0)?;
        let mut order = defaults();
        if let Some(data) = record.bytes {
            order = data.try_into().map_err(|_| DAMAGED)?;
            let mut sorted = order;
            sorted.sort_unstable();
            if sorted != defaults() {
                return Err(DAMAGED);
            }
        }
        self.mapping = record.revision;
        self.order = order;
        Ok(())
    }

    // Refresh only at user actions. Painting and input never scan the disk.
    fn refresh(&mut self, slots: usize) -> Result<()> {
        self.records.clear();
        self.choices.clear();
        self.mapping_error = self.load_order().err();
        if let Some(reason) = self.mapping_error {
            return Err(reason);
        }
        let store = self.store.as_ref().unwrap();
        for &profile in &self.order[..slots] {
            self.records
                .push(store.read(profile).map(|r| (r.revision, r.bytes.is_some())));
        }
        Ok(())
    }

    pub(super) fn view(&self, room: &Table) -> mlua::Result<()> {
        room.set("profiles", self.order.as_slice())?;
        room.set("progressWarning", self.mapping_error)?;
        let states = self
            .records
            .iter()
            .map(|r| match r {
                Ok((_, true)) => "Saved",
                Ok((_, false)) => "Empty",
                Err(reason) => reason,
            })
            .collect::<Vec<_>>();
        room.set("progress", states)?;
        let labels = self
            .choices
            .iter()
            .skip(self.first)
            .take(6)
            .map(|(_, _, label)| label.as_str())
            .collect::<Vec<_>>();
        room.set("sources", labels)?;
        room.set("moreSources", self.choices.len() > 6)?;
        if let Some(store) = &self.store {
            room.set("progressBuild", &store.build[..12])?;
        }
        Ok(())
    }

    pub(super) fn request(
        &mut self,
        request: &Table,
        slots: usize,
        recent: &[Cartridge],
    ) -> Result<&'static str> {
        let invalid = "Choose a local profile.";
        let action: String = request.get("progress").map_err(|_| invalid)?;
        if action == "show" {
            self.refresh(slots)?;
            return Ok("");
        }
        let seat = request
            .get::<usize>("seat")
            .ok()
            .filter(|n| (1..=slots).contains(n))
            .ok_or(invalid)?
            - 1;
        let store = self.store.as_ref().ok_or(UNAVAILABLE)?;
        let profile = self.order[seat];
        let message = match action.as_str() {
            "bind" | "defaults" => {
                let mut next = defaults();
                if action == "bind" {
                    let id = request.get::<u8>("id").map_err(|_| invalid)?;
                    next = self.order;
                    next.swap(
                        seat,
                        self.order.iter().position(|&p| p == id).ok_or(invalid)?,
                    );
                }
                store.write(0, self.mapping, Some(&next))?;
                "Local profiles saved."
            }
            "list" => {
                self.first = 0;
                self.choices.clear();
                let names = recent
                    .iter()
                    .map(|c| (crate::files::hex(&c.digest), c.label.as_str()))
                    .collect::<std::collections::HashMap<_, _>>();
                for build in store.builds(profile)? {
                    let source = Store {
                        root: store.root.clone(),
                        build,
                    };
                    if let Ok(Record {
                        revision,
                        bytes: Some(_),
                    }) = source.read(profile)
                    {
                        let name = names.get(&source.build).copied().unwrap_or("Other build");
                        let label = format!("{name:.22}    {}", &source.build[..16]);
                        self.choices.push((source.build, revision, label));
                    }
                }
                return Ok("");
            }
            "more" => {
                self.first = if self.first + 6 < self.choices.len() {
                    self.first + 6
                } else {
                    0
                };
                return Ok("");
            }
            "copy" | "reset" => {
                let (revision, _) = (*self.records.get(seat).ok_or(invalid)?)?;
                let bytes = if action == "copy" {
                    let row = request
                        .get::<usize>("row")
                        .ok()
                        .filter(|n| (1..=6).contains(n))
                        .ok_or(invalid)?;
                    let (build, expected, _) =
                        self.choices.get(self.first + row - 1).ok_or(invalid)?;
                    let source = Store {
                        root: store.root.clone(),
                        build: build.clone(),
                    }
                    .read(profile)?;
                    if source.revision != *expected || source.bytes.is_none() {
                        return Err(STALE);
                    }
                    source.bytes
                } else {
                    None
                };
                store.write(profile, revision, bytes.as_deref())?;
                if bytes.is_some() {
                    "Progress copied. Original kept."
                } else {
                    "Local progress cleared."
                }
            }
            _ => return Err(invalid),
        };
        self.refresh(slots)?;
        Ok(message)
    }

    pub(super) fn for_room(&self) -> Self {
        Self {
            store: self.store.clone(),
            order: self.order,
            mapping_error: self.mapping_error,
            ..Default::default()
        }
    }

    pub fn launch(&mut self, slots: usize) -> Vec<Option<Vec<u8>>> {
        let ids = self.order[..slots]
            .iter()
            .map(|&id| Some(usize::from(id - 1)))
            .collect::<Vec<_>>();
        self.launch_slots(ids)
    }

    pub(super) fn launch_room(
        &mut self,
        digest: &[u8; 32],
        owners: &[u8],
        owner: u8,
    ) -> ax_core::save_slot::Saves {
        let build = crate::files::hex(digest);
        if self.store.as_ref().map(|store| store.build.as_str()) != Some(build.as_str()) {
            self.select(digest);
        }
        let mut local = 0;
        let ids = owners
            .iter()
            .map(|&seat_owner| {
                if seat_owner != owner {
                    return None;
                }
                let id = self.order[local];
                local += 1;
                Some(usize::from(id - 1))
            })
            .collect::<Vec<_>>();
        self.launch_slots(ids)
    }

    fn launch_slots(&mut self, ids: Vec<Option<usize>>) -> ax_core::save_slot::Saves {
        let mut values = vec![None; ids.len()];
        self.warning = Default::default();
        if let Err(reason) = self.prepare(ids, &mut values) {
            self.warning.set(reason).unwrap();
        }
        values
    }

    fn prepare(&mut self, ids: Vec<Option<usize>>, values: &mut [Option<Vec<u8>>]) -> Result<()> {
        // A second window can edit its own assignments. Use the profiles
        // the player saw in this setup, including on F5. Reload their data.
        if let Some(reason) = self.mapping_error {
            return Err(reason);
        }
        let store = self.store.as_ref().ok_or(UNAVAILABLE)?;
        let mut revisions = vec![None; MAX_SLOTS];
        let bindings =
            LocalSaveBindings::new(values.len(), &ids, revisions.len()).map_err(|_| DAMAGED)?;
        let mut issue = None;
        for (i, value) in values.iter_mut().enumerate() {
            let Some(id) = bindings.local_store(i) else {
                continue;
            };
            match store.read((id + 1) as u8) {
                Ok(record) => {
                    revisions[id] = record.revision;
                    *value = record.bytes;
                }
                Err(reason) => issue = Some(reason),
            }
        }
        if let Some(reason) = issue {
            return Err(reason);
        }
        self.worker = Some(writer::Worker::start(
            store.clone(),
            ids,
            revisions,
            self.warning.clone(),
        )?);
        Ok(())
    }

    pub fn sink(&self) -> Option<Sink> {
        self.worker.as_ref().map(|w| w.sink.clone())
    }

    pub fn finish(&mut self) -> Option<&'static str> {
        if let Some(worker) = self.worker.take() {
            worker.finish();
        }
        self.warning.get().copied()
    }
}

#[test]
fn progress_worker_drains_in_order_and_rejects_stale_saves() {
    use ax_core::game::ConfirmedSave;
    let home = tempfile::tempdir().unwrap();
    let mut progress = Progress::open(Some(home.path()));
    progress.select(&[0x33; 32]);
    assert_eq!(progress.launch(1), [None]);
    let store = progress.store.as_ref().unwrap().clone();
    let submit = |p: &Progress, tick, bytes| {
        p.sink().unwrap().submit(ConfirmedSave {
            slot: 1,
            tick,
            bytes,
        });
    };
    submit(&progress, 1, Some(vec![1]));
    submit(&progress, 2, None);
    submit(&progress, 3, Some(vec![3]));
    assert_eq!(progress.finish(), None);
    let mut other = defaults();
    other.swap(0, 1);
    store.write(0, None, Some(&other)).unwrap();
    assert_eq!(progress.launch(1), [Some(vec![3])]);
    let revision = store.read(1).unwrap().revision;
    // A second Console resets the same profile before our confirmation.
    let clear = store.write(1, revision, None).unwrap();
    submit(&progress, 4, Some(vec![4]));
    assert_eq!(progress.finish(), Some(STALE));
    assert_eq!(progress.launch(1), [None]);
    assert_eq!(progress.finish(), None);
    assert_eq!(store.read(1).unwrap().revision, clear);
    let mut unavailable = Progress::open(None);
    unavailable.select(&[0x33; 32]);
    assert_eq!(unavailable.launch(2), [None, None]);
    assert!(unavailable.sink().is_none());
    assert_eq!(unavailable.finish(), Some(UNAVAILABLE));
}

#[test]
fn room_launch_maps_sparse_local_profiles_and_ignores_remote_saves() {
    use ax_core::game::ConfirmedSave;
    let home = tempfile::tempdir().unwrap();
    let digest = [0x44; 32];
    let mut progress = Progress::open(Some(home.path()));
    progress.select(&digest);
    let store = progress.store.as_ref().unwrap().clone();
    let mut order = defaults();
    order.swap(0, 1);
    store.write(0, None, Some(&order)).unwrap();
    store.write(1, None, Some(b"profile one")).unwrap();
    store.write(2, None, Some(b"profile two")).unwrap();
    progress.select(&digest);
    let mut room = progress.for_room();
    assert_eq!(
        room.launch_room(&digest, &[0, 1, 2, 3], 3),
        [None, None, None, Some(b"profile two".to_vec())]
    );
    assert_eq!(room.finish(), None);
    let owners = [0, 1, 0, 1];
    assert_eq!(
        room.launch_room(&digest, &owners, 1),
        [
            None,
            Some(b"profile two".to_vec()),
            None,
            Some(b"profile one".to_vec()),
        ]
    );
    let sink = room.sink().unwrap();
    for (slot, bytes) in [
        (1, Some(vec![10])),
        (2, Some(vec![20])),
        (3, Some(vec![30])),
        (4, None),
    ] {
        sink.submit(ConfirmedSave {
            slot,
            tick: 1,
            bytes,
        });
    }
    drop(sink);
    assert_eq!(room.finish(), None);
    assert_eq!(store.read(1).unwrap().bytes, None);
    assert_eq!(store.read(2).unwrap().bytes, Some(vec![20]));
    assert_eq!(store.read(0).unwrap().bytes, Some(order.to_vec()));
    assert_eq!(store.read(3).unwrap().bytes, None);
}
