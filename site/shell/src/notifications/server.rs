//! Apps' notifications, which the page sends.
use std::cell::Cell;

use crate::platform::host;

#[derive(Clone, Copy)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    #[allow(dead_code)]
    Closed = 3,
}

pub enum Picture {
    #[allow(dead_code)]
    Pixels {
        width: u32,
        height: u32,
        rowstride: usize,
        alpha: bool,
        data: Vec<u8>,
    },
    Named(String),
}

pub struct Incoming {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub urgency: u8,
    pub timeout: i32,
    pub desktop_entry: String,
    pub pictures: Vec<Picture>,
    pub resident: bool,
    pub transient: bool,
}

thread_local! {
    static NEXT: Cell<u32> = const { Cell::new(1) };
}

/// A notification from the app `id`, called `app`.
pub fn send(id: &str, app: &str, summary: &str, body: &str, actions: &[String]) {
    let number = NEXT.replace(NEXT.get() + 1);
    super::receive(Incoming {
        id: number,
        app: app.into(),
        summary: summary.into(),
        body: body.into(),
        actions: actions.iter().map(|a| (a.clone(), a.clone())).collect(),
        urgency: 1,
        timeout: -1,
        desktop_entry: id.into(),
        pictures: vec![Picture::Named(id.into())],
        resident: false,
        transient: false,
    });
}

pub fn start() {}

pub fn closed(_: u32, _: Reason) {}

pub fn invoked(_: u32, key: String, _: Option<String>, _: bool) {
    host().run(&crate::core::compositor::focused_output(), vec!["action".into(), key]);
}
