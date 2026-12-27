//! Only the desktop owns this ordered channel. Never skip a confirmed clear.
use super::{
    Result,
    store::{Revision, Store, UNAVAILABLE},
};
use ax_core::game::ConfirmedSave;
use std::{
    sync::{Arc, OnceLock, mpsc},
    thread::{self, JoinHandle},
};

pub(crate) type Warning = Arc<OnceLock<&'static str>>;

#[derive(Clone)]
pub(crate) struct Sink {
    ready: mpsc::SyncSender<(usize, Option<Vec<u8>>)>,
    warning: Warning,
    ids: Vec<Option<usize>>,
}

impl Sink {
    pub(crate) fn submit(&self, effect: ConfirmedSave) {
        // A remote slot never competes for a place in the local disk queue.
        let Some(&Some(id)) = effect
            .slot
            .checked_sub(1)
            .and_then(|i| self.ids.get(usize::from(i)))
        else {
            return;
        };
        // Stop after a gap. The worker drains prior requests in order.
        if self.warning.get().is_none() && self.ready.try_send((id, effect.bytes)).is_err() {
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
        let players = ids.iter().flatten().count();
        // Room for an entire prediction window of local confirmations.
        let (ready, receive) = mpsc::sync_channel(players * ax_core::MAX_PREDICTION);
        let sink = Sink {
            ready,
            warning: warning.clone(),
            ids,
        };
        let thread = thread::Builder::new()
            .spawn(move || {
                for (id, bytes) in receive {
                    match store.write((id + 1) as u8, revisions[id], bytes.as_deref()) {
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
