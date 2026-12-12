//! Airplane mode: every radio (Wi-Fi, Bluetooth, mobile broadband) blocked through the
//! kernel's rfkill device, as the laptop's airplane key does. Reading /dev/rfkill lists each
//! radio as it opens and reports every change after; one CHANGE_ALL event written to it
//! blocks or unblocks them all. It runs with an invalid config.ini too, so the key works.

use std::{cell::RefCell, collections::BTreeMap, fs::File, io::Write};

use async_io::Async;
use futures_lite::AsyncReadExt;

use crate::core::{ipc, windows};
use crate::notifications::osd;

const DEVICE: &str = "/dev/rfkill";
const OP_DEL: u8 = 1;
const OP_CHANGE: u8 = 2;
const OP_CHANGE_ALL: u8 = 3;

/// One struct rfkill_event: the radio's index, its type, the operation, and whether
/// software or its switch blocks it. The kernel hands one to each read.
#[derive(Debug, PartialEq)]
struct Event {
    idx: u32,
    op: u8,
    blocked: bool,
}

fn parse(b: &[u8; 8]) -> Event {
    Event { idx: u32::from_ne_bytes([b[0], b[1], b[2], b[3]]), op: b[5], blocked: b[6] != 0 || b[7] != 0 }
}

thread_local! {
    /// Whether each radio, by index, is blocked.
    static RADIOS: RefCell<BTreeMap<u32, bool>> = const { RefCell::new(BTreeMap::new()) };
}

pub fn available() -> bool {
    RADIOS.with(|r| !r.borrow().is_empty())
}

/// Whether every radio is blocked.
pub fn airplane() -> bool {
    RADIOS.with(|r| r.borrow().values().all(|b| *b)) && available()
}

/// Blocks or unblocks every radio; from the panel (`shown`), which shows it already, the
/// OSD keeps quiet.
pub fn set(on: bool, shown: bool) -> bool {
    if shown {
        osd::quiet("airplane");
    }
    let event = [0, 0, 0, 0, 0, OP_CHANGE_ALL, on as u8, 0];
    File::options().write(true).open(DEVICE).and_then(|mut f| f.write_all(&event)).is_ok()
}

fn heard(event: Event) {
    RADIOS.with(|r| {
        let mut r = r.borrow_mut();
        if event.op == OP_DEL {
            r.remove(&event.idx);
        } else {
            r.insert(event.idx, event.blocked);
        }
    });
    let on = airplane();
    if osd::changed("airplane", Some(on as u8 as f64)) && event.op == OP_CHANGE {
        osd::show("airplane", if on { "Airplane mode on" } else { "Airplane mode off" }, "");
    }
    let available = available();
    windows::publish("network.radio", move |w| {
        let g = w.global::<crate::Network>();
        g.set_radio_available(available);
        g.set_airplane_mode(on);
    });
    super::publish_bar();
}

fn command(args: &str) -> String {
    let target = match args {
        "" | "get" => None,
        "on" => Some(true),
        "off" => Some(false),
        "toggle" => Some(!airplane()),
        other => return format!("error: airplane takes on, off, or toggle, not {other}"),
    };
    match target {
        _ if !available() => "error: no airplane switch here".into(),
        None => if airplane() { "on" } else { "off" }.into(),
        Some(on) if set(on, false) => if on { "on" } else { "off" }.into(),
        Some(_) => "error: could not change airplane".into(),
    }
}

pub fn start() {
    ipc::register("airplane", "[get|on|off|toggle]", command);
    let Ok(device) = File::open(DEVICE).and_then(Async::new) else { return };
    let _ = slint::spawn_local(async move {
        let mut event = [0u8; 8];
        while (&device).read_exact(&mut event).await.is_ok() {
            heard(parse(&event));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rfkill_events() {
        // idx 1, type 2 (Bluetooth), op 0 (add), soft 1, hard 0.
        let mut raw = [0u8; 8];
        raw[..4].copy_from_slice(&1u32.to_ne_bytes());
        raw[4..].copy_from_slice(&[2, 0, 1, 0]);
        assert_eq!(parse(&raw), Event { idx: 1, op: 0, blocked: true });
        raw[4..].copy_from_slice(&[1, 2, 0, 1]);
        assert_eq!(parse(&raw), Event { idx: 1, op: OP_CHANGE, blocked: true });
        raw[4..].copy_from_slice(&[1, 2, 0, 0]);
        assert_eq!(parse(&raw), Event { idx: 1, op: OP_CHANGE, blocked: false });
    }
}
