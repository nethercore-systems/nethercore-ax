//! Only the desktop owns this ordered channel. Never skip a confirmed clear.
use super::{
    Result,
    store::{Revision, Store, UNAVAILABLE},
};
use ax_core::{game::ConfirmedSave, save_slot::LocalSaveBindings};
use std::{
    sync::{Arc, OnceLock, mpsc},
    thread::{self, JoinHandle},
};

pub(crate) type Warning = Arc<OnceLock<&'static str>>;

#[derive(Clone)]
pub(crate) struct Sink {
    ready: mpsc::SyncSender<ConfirmedSave>,
    warning: Warning,
}

impl Sink {
    pub(crate) fn submit(&self, effect: ConfirmedSave) {
        // Stop after a gap. The worker drains prior requests in order.
        if self.warning.get().is_none() && self.ready.try_send(effect).is_err() {
            self.warning
                .get_or_init(|| "Saving stopped. Disk busy or unavailable.");
        }
    }
}

pub(super) struct Worker {
    pub sink: Sink,
    thread: JoinHandle<()>,
}

impl Worker {
    pub fn start(
        store: Store,
        ids: Vec<Option<usize>>,
        mut revisions: Vec<Revision>,
        warning: Warning,
    ) -> Result<Self> {
        // Room for an entire prediction window of confirmations.
        let (ready, receive) = mpsc::sync_channel(ids.len() * ax_core::MAX_PREDICTION);
        let sink = Sink {
            ready,
            warning: warning.clone(),
        };
        let thread = thread::Builder::new()
            .spawn(move || {
                // Validated before Game initialization. Only local owners have a store.
                let bindings = LocalSaveBindings::new(ids.len(), &ids, revisions.len()).unwrap();
                for effect in receive {
                    let Some(id) = bindings.local_store(usize::from(effect.slot - 1)) else {
                        continue;
                    };
                    match store.write((id + 1) as u8, revisions[id], effect.bytes.as_deref()) {
                        Ok(next) => revisions[id] = next,
                        Err(reason) => {
                            warning.get_or_init(|| reason);
                            break;
                        }
                    }
                }
            })
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self { sink, thread })
    }

    pub fn finish(self) {
        let warning = self.sink.warning.clone();
        drop(self.sink);
        if self.thread.join().is_err() {
            warning.get_or_init(|| UNAVAILABLE);
        }
    }
}
