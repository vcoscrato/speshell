//! Activity chips in the bar: running tools (hooked once `tools/` lands) and activities
//! published via `msg activity set`. The 1 s elapsed ticker runs only while at least one
//! activity exists, so the shell sleeps at idle.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::json;
use slint::{ModelRc, SharedString, VecModel};

use crate::ActivityChipData;
use crate::core::{ipc, windows};

const STATES: &[&str] = &["active", "busy"];
const TONES: &[&str] = &["neutral", "accent", "success", "warning", "error"];

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ActivityAction {
    pub id: String,
    pub label: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ActivityEntry {
    pub id: String,
    pub state: String,
    pub label: String,
    pub detail: String,
    pub icon_name: String,
    pub tone: String,
    pub actions: Vec<ActivityAction>,
    pub started_at: SystemTime,
}

impl ActivityEntry {
    fn same_content(&self, o: &Self) -> bool {
        (self.id.as_str(), self.state.as_str(), self.label.as_str(), self.detail.as_str(), self.icon_name.as_str(), self.tone.as_str(), &self.actions)
            == (o.id.as_str(), o.state.as_str(), o.label.as_str(), o.detail.as_str(), o.icon_name.as_str(), o.tone.as_str(), &o.actions)
    }

    fn to_chip(&self, now: SystemTime) -> ActivityChipData {
        let s = now.duration_since(self.started_at).map_or(0, |d| d.as_secs());
        let elapsed = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
        ActivityChipData {
            id: self.id.as_str().into(),
            label: self.label.as_str().into(),
            detail: self.detail.as_str().into(),
            elapsed: elapsed.into(),
            icon: self.icon_name.as_str().into(),
            tone: if self.tone == "neutral" { "" } else { self.tone.as_str() }.into(),
            busy: self.state == "busy",
            has_actions: !self.actions.is_empty(),
            hint: match self.actions.as_slice() {
                [] => SharedString::new(),
                [first] => format!("Click to {}", first.label.to_lowercase()).into(),
                [first, second, ..] => format!("Click to {}, right-click to {}", first.label.to_lowercase(), second.label.to_lowercase()).into(),
            },
        }
    }
}

/// What runs when an activity's action is picked: its id and the action's.
type ActionHandler = Rc<dyn Fn(&str, &str)>;

#[derive(Default)]
struct Store {
    tools: Vec<ActivityEntry>,
    published: Vec<ActivityEntry>,
    action_handlers: Vec<ActionHandler>,
    refresh_handlers: Vec<Rc<dyn Fn()>>,
    ticker: slint::Timer,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
    static MODEL: Rc<VecModel<ActivityChipData>> = Rc::new(VecModel::default());
}

fn valid_id(id: &str) -> bool {
    let mut b = id.bytes();
    b.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-'))
}

fn merged(store: &Store) -> Vec<ActivityEntry> {
    let mut all: Vec<ActivityEntry> =
        store.tools.iter().filter(|t| !store.published.iter().any(|p| p.id == t.id)).cloned().chain(store.published.iter().cloned()).collect();
    all.sort_by_key(|a| a.started_at);
    all
}

fn sync_model() {
    let now = SystemTime::now();
    let (rows, has_any) = STORE.with(|s| {
        let all = merged(&s.borrow());
        (all.iter().map(|a| a.to_chip(now)).collect::<Vec<_>>(), !all.is_empty())
    });
    MODEL.with(|m| crate::components::sync_rows(m, rows));
    STORE.with(|s| {
        let store = s.borrow();
        if has_any {
            if !store.ticker.running() {
                store.ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), sync_model);
            }
        } else {
            store.ticker.stop();
        }
    });
}

pub fn set_tools(supplied: Vec<ActivityEntry>) {
    let changed = STORE.with(|s| {
        let mut store = s.borrow_mut();
        if store.tools.len() == supplied.len() && store.tools.iter().zip(&supplied).all(|(a, b)| a.same_content(b)) {
            return false;
        }
        store.tools = supplied
            .into_iter()
            .map(|mut item| {
                if let Some(prev) = store.tools.iter().find(|p| p.id == item.id) {
                    item.started_at = prev.started_at;
                }
                item.label = if item.label.trim().is_empty() { item.id.clone() } else { item.label.trim().into() };
                item.detail = item.detail.trim().into();
                item.icon_name = if item.icon_name.trim().is_empty() { "info".into() } else { item.icon_name.trim().into() };
                item
            })
            .collect();
        true
    });
    if changed {
        sync_model();
    }
}

pub fn on_action(f: impl Fn(&str, &str) + 'static) {
    STORE.with(|s| s.borrow_mut().action_handlers.push(Rc::new(f)));
}

pub fn on_refresh(f: impl Fn() + 'static) {
    STORE.with(|s| s.borrow_mut().refresh_handlers.push(Rc::new(f)));
}

fn publish(id: &str, state: &str, label: &str, detail: &str, icon: &str, tone: &str) -> bool {
    let (id, state) = (id.trim().to_ascii_lowercase(), state.trim().to_ascii_lowercase());
    let tone = if tone.trim().is_empty() { "neutral".into() } else { tone.trim().to_ascii_lowercase() };
    if !valid_id(&id) || !STATES.contains(&state.as_str()) || !TONES.contains(&tone.as_str()) {
        return false;
    }
    let (label, icon) = (label.trim(), icon.trim());
    STORE.with(|s| {
        let mut store = s.borrow_mut();
        let started_at = store.published.iter().find(|a| a.id == id).map_or_else(SystemTime::now, |a| a.started_at);
        store.published.retain(|a| a.id != id);
        store.published.push(ActivityEntry {
            label: if label.is_empty() { id.clone() } else { label.into() },
            detail: detail.trim().into(),
            icon_name: if icon.is_empty() { "info".into() } else { icon.into() },
            id,
            state,
            tone,
            actions: Vec::new(),
            started_at,
        });
    });
    sync_model();
    true
}

fn act(activity_id: &str, index: i32) {
    let found = (index >= 0)
        .then(|| {
            STORE.with(|s| {
                let store = s.borrow();
                let action_id = merged(&store).into_iter().find(|a| a.id == activity_id)?.actions.get(index as usize)?.id.clone();
                Some((action_id, store.action_handlers.clone()))
            })
        })
        .flatten();
    if let Some((action_id, handlers)) = found {
        handlers.iter().for_each(|h| h(activity_id, &action_id));
    }
}

fn split_args(input: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut has) = (Vec::new(), String::new(), None, false);
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (_, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn handle_ipc(args: &str) -> String {
    let parts = split_args(args);
    match parts.first().map(String::as_str).unwrap_or("list") {
        "list" => {
            let list: Vec<serde_json::Value> = STORE.with(|s| {
                merged(&s.borrow())
                    .into_iter()
                    .map(|a| {
                        json!({
                            "id": a.id, "state": a.state, "label": a.label, "detail": a.detail,
                            "iconName": a.icon_name, "tone": a.tone,
                            "actions": a.actions.iter().map(|x| json!({"id": x.id, "label": x.label})).collect::<Vec<_>>(),
                            "startedAt": a.started_at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
                        })
                    })
                    .collect()
            });
            serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
        }
        "set" if (4..=7).contains(&parts.len()) => {
            let get = |i, d| parts.get(i).map_or(d, String::as_str);
            let detail = match get(4, "") {
                "-" => "",
                d => d,
            };
            if publish(&parts[1], &parts[2], &parts[3], detail, get(5, "info"), get(6, "neutral")) {
                "ok".into()
            } else {
                "error: not an activity: the id is letters, digits, and . _ -, the state active or busy, and the tone neutral, accent, success, warning, or error".into()
            }
        }
        "set" => "error: activity set ID STATE LABEL [DETAIL] [ICON] [TONE]".into(),
        "clear" => match parts.get(1) {
            Some(id) => {
                let key = id.trim().to_ascii_lowercase();
                if STORE.with(|s| {
                    let mut st = s.borrow_mut();
                    let n = st.published.len();
                    st.published.retain(|a| a.id != key);
                    st.published.len() != n
                }) {
                    sync_model();
                }
                "ok".into()
            }
            None => "error: activity clear ID".into(),
        },
        "refresh" => {
            STORE.with(|s| s.borrow().refresh_handlers.clone()).iter().for_each(|h| h());
            "ok".into()
        }
        other => format!("error: unknown activity command: {other}"),
    }
}

pub fn start() {
    let model = MODEL.with(Rc::clone);
    windows::publish("activity", move |w| {
        let model = model.clone();
        let g = w.global::<crate::Activity>();
        g.set_chips(ModelRc::from(model));
        g.on_act(|id, idx| act(&id, idx));
    });
    ipc::register("activity", "[list|set ID STATE LABEL [DETAIL] [ICON] [TONE]|clear ID|refresh]", handle_ipc);
}
