//! Trusted in-process GGRS messages. Direct play validates remote samples
//! before submission. Replay supplies the same endpoint from a recording.
use super::{Message, NonBlockingSocket};
use std::{cell::RefCell, rc::Rc};

pub(super) struct Link(Rc<RefCell<Inboxes>>);

struct Inboxes {
    queue: [Vec<(u8, Message)>; 2],
    limit: usize,
    peak: usize,
    overflow: bool,
}

impl Link {
    pub fn new(limit: usize) -> Self {
        Self(Rc::new(RefCell::new(Inboxes {
            queue: Default::default(),
            limit,
            peak: 0,
            overflow: false,
        })))
    }

    pub fn port(&self, id: u8) -> impl NonBlockingSocket<u8> + 'static {
        Port(id, self.0.clone())
    }

    pub fn overflow(&self) -> bool {
        self.0.borrow().overflow
    }

    pub fn peak(&self) -> usize {
        self.0.borrow().peak
    }
}

struct Port(u8, Rc<RefCell<Inboxes>>);

impl NonBlockingSocket<u8> for Port {
    fn send_to(&mut self, msg: &Message, to: &u8) {
        let mut link = self.1.borrow_mut();
        let limit = link.limit;
        let queue = &mut link.queue[usize::from(*to)];
        if queue.len() == limit {
            link.overflow = true;
            return;
        }
        queue.push((self.0, msg.clone()));
        let queued = queue.len();
        link.peak = link.peak.max(queued);
    }

    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        std::mem::take(&mut self.1.borrow_mut().queue[usize::from(self.0)])
    }
}
