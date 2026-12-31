//! Per-window draw times since the previous `msg frames` request.
use super::spec::WindowKind;
use std::{cell::RefCell, collections::BTreeMap, time::Duration};

#[derive(Default)]
struct Stats {
    count: u64,
    total: Duration,
    longest: Duration,
    size: (u32, u32),
}

thread_local! {
    static STATS: RefCell<BTreeMap<String, Stats>> = const { RefCell::new(BTreeMap::new()) };
}

pub(super) fn record(kind: &WindowKind, elapsed: Duration, size: (u32, u32)) {
    let update = |name: &str| {
        STATS.with_borrow_mut(|stats| {
            let s = match stats.get_mut(name) {
                Some(s) => s,
                None => stats.entry(name.into()).or_default(),
            };
            s.count += 1;
            s.total += elapsed;
            s.longest = s.longest.max(elapsed);
            s.size = size;
        });
    };
    match kind {
        WindowKind::Layer(spec) => update(&spec.borrow().namespace),
        WindowKind::Lock(output) => update(&format!("speshell-lock:{output}")),
    }
}

pub fn report() -> String {
    STATS
        .take()
        .into_iter()
        .map(|(name, s)| {
            let (w, h) = s.size;
            let mean = s.total.as_secs_f64() * 1000.0 / s.count as f64;
            let max = s.longest.as_secs_f64() * 1000.0;
            format!("{name} {w}x{h}: {} frames, mean {mean:.2} ms, max {max:.2} ms", s.count)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
