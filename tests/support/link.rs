use ggrs::{Message, NonBlockingSocket};
use std::{cell::RefCell, rc::Rc};
#[derive(Default)]
pub struct Link {
    pub inbox: [Vec<(u8, Message)>; 2],
    pub hold_a: bool,
}
#[derive(Clone)]
pub struct Port(pub u8, pub Rc<RefCell<Link>>);
impl NonBlockingSocket<u8> for Port {
    fn send_to(&mut self, msg: &Message, to: &u8) {
        let mut link = self.1.borrow_mut();
        let q = &mut link.inbox[usize::from(*to)];
        assert!(q.len() < 256, "fixture message bound");
        q.push((self.0, msg.clone()));
    }
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        let mut link = self.1.borrow_mut();
        if self.0 == 0 && link.hold_a {
            return vec![];
        }
        std::mem::take(&mut link.inbox[usize::from(self.0)])
    }
}
