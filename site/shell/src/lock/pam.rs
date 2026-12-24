//! The lock's password check. Here any password opens it.
use std::time::Duration;

use crate::gate::Secret;

pub enum Event {
    #[allow(dead_code)]
    Said {
        text: String,
        error: bool,
    },
    #[allow(dead_code)]
    Asks {
        prompt: String,
        visible: bool,
    },
    Done(Outcome),
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failed,
    MaxTries,
    Error,
}

pub struct Check;

impl Check {
    pub fn answer(&self, _: Secret) {}
}

pub fn check(_: &str, _: &str, _: Option<Secret>, tell: impl Fn(Event) + Send + 'static) -> Check {
    slint::Timer::single_shot(Duration::from_millis(450), move || tell(Event::Done(Outcome::Success)));
    Check
}

pub fn current_user() -> (String, String) {
    ("you".into(), "You".into())
}
