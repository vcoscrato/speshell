//! xdg-activation: a token asked for with the click that sent the user to an app (a
//! notification's action), so that app may take the focus.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use smithay_client_toolkit::activation::{ActivationHandler, RequestData};

use super::{LayerWindow, Shell};

type Done = Box<dyn FnOnce(Option<String>)>;

thread_local! {
    /// The requests waiting for their token, by number, and the last number given.
    static PENDING: RefCell<(u64, HashMap<u64, Done>)> = RefCell::new((0, HashMap::new()));
}

/// Takes a request: `done` hears its token, or None if none comes within half a second.
pub(super) fn ask(done: impl FnOnce(Option<String>) + 'static) -> u64 {
    let id = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.0 += 1;
        let id = p.0;
        p.1.insert(id, Box::new(done));
        id
    });
    slint::Timer::single_shot(Duration::from_millis(500), move || finish(id, None));
    id
}

fn finish(id: u64, token: Option<String>) {
    if let Some(done) = PENDING.with(|p| p.borrow_mut().1.remove(&id)) {
        done(token);
    }
}

impl Shell {
    /// Asks the compositor for request `id`'s token, with the last input's serial and the
    /// surface of `window`; without xdg-activation, there is none.
    pub(super) fn request_token(&mut self, id: u64, window: Option<Rc<LayerWindow>>) {
        let Some(activation) = &self.activation else { return finish(id, None) };
        let surface =
            window.and_then(|w| self.surfaces.iter().find(|s| Rc::ptr_eq(&s.adapter, &w))).and_then(|s| s.role.as_ref()).map(|r| r.wl_surface().clone());
        let seat_and_serial = self.seat_state.seats().next().zip((self.serial != 0).then_some(self.serial));
        activation.request_token(&self.qh, RequestData { app_id: None, seat_and_serial, surface, udata: id });
    }
}

impl ActivationHandler for Shell {
    type RequestUdata = u64;
    fn new_token(&mut self, token: String, data: &RequestData<u64>) {
        finish(data.udata, Some(token));
    }
}
