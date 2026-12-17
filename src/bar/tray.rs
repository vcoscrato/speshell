//! System tray: `org.kde.StatusNotifierWatcher` server + `StatusNotifierItem` host,
//! per-item signal subscriptions, ARGB32 pixmap & icon theme resolution, dbusmenu dropdowns,
//! and hidden-app detection.
use std::{
    cell::RefCell,
    collections::HashMap,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_lite::StreamExt;
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use zbus::{
    Connection,
    fdo::RequestNameReply,
    interface,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Value},
};

use crate::TrayItemData;
use crate::bar::{panels, tray_menu};
use crate::core::{Task, bus, hyprland, icon_theme, ipc, windows, within};
use crate::launcher::apps::{self, App};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const SNI_KDE: &str = "org.kde.StatusNotifierItem";
const SNI_FDO: &str = "org.freedesktop.StatusNotifierItem";
const TIMEOUT: Duration = Duration::from_secs(2);
const TARGET_ICON_PX: i32 = 36;
const ICON_PX: u32 = 24;
const ICON_MAX_PX: u32 = 64;

// ── org.kde.StatusNotifierWatcher ─────────────────────────────────────────────

#[derive(Default)]
struct WatcherData {
    items: Vec<String>,
}

impl WatcherData {
    fn add_item(&mut self, key: &str) -> bool {
        if self.items.iter().any(|item| item == key) {
            return false;
        }
        self.items.push(key.to_owned());
        true
    }
}

struct Watcher {
    data: Arc<Mutex<WatcherData>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: String,
    ) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let Some((bus_name, path)) = parse_sni_service(&service, &sender) else { return };
        let key = format!("{bus_name}{path}");
        if self.data.lock().unwrap().add_item(&key) {
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
            let _ = slint::invoke_from_event_loop(move || register_item(key, bus_name, sender, path));
        }
    }

    async fn register_status_notifier_host(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, _service: String) {
        let _ = Self::status_notifier_host_registered(&emitter).await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.data.lock().unwrap().items.clone()
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_item_unregistered(emitter: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn parse_sni_service(service: &str, sender: &str) -> Option<(String, String)> {
    let s = service.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with('/') {
        (!sender.is_empty()).then(|| (sender.to_string(), s.to_string()))
    } else if let Some((bus, rest)) = s.split_once('/') {
        Some((bus.to_string(), format!("/{rest}")))
    } else {
        Some((s.to_string(), "/StatusNotifierItem".to_string()))
    }
}

// ── Host state ────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Item {
    key: String,
    owner: String,
    path: String,
    iface: &'static str,
    id: String,
    title: String,
    tooltip_title: String,
    status: String,
    icon_name: String,
    icon_theme_path: String,
    attention_icon_name: String,
    menu_path: String,
    item_is_menu: bool,
    named_icon: Option<Image>,
    pixmap_icon: Option<Image>,
    named_attention_icon: Option<Image>,
    pixmap_attention_icon: Option<Image>,
    _watch: Option<Task>,
}

impl Item {
    fn label(&self) -> &str {
        [&self.tooltip_title, &self.title, &self.id].into_iter().find(|s| !s.is_empty()).map_or("System tray icon", String::as_str)
    }

    fn has_menu(&self) -> bool {
        !self.menu_path.is_empty() && self.menu_path != "/NO_DBUSMENU"
    }

    fn to_row(&self) -> TrayItemData {
        let icon = if self.status == "NeedsAttention" { self.named_attention_icon.clone().or_else(|| self.pixmap_attention_icon.clone()) } else { None }
            .or_else(|| self.named_icon.clone())
            .or_else(|| self.pixmap_icon.clone());
        TrayItemData { key: self.key.as_str().into(), label: self.label().into(), icon: icon.unwrap_or_default() }
    }
}

#[derive(Default)]
struct Host {
    items: Vec<Item>,
    watcher_data: Option<Arc<Mutex<WatcherData>>>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
    static MODEL: Rc<VecModel<TrayItemData>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut Host) -> T) -> T {
    HOST.with(|h| f(&mut h.borrow_mut()))
}

fn sync_model() {
    let rows: Vec<_> = with(|h| h.items.iter().filter(|i| i.status != "Passive").map(Item::to_row).collect());
    MODEL.with(|m| crate::components::sync_rows(m, rows));
}

// ── Icons ─────────────────────────────────────────────────────────────────────

fn decode_argb_pixmap(value: &OwnedValue) -> Option<(u32, u32, Vec<u8>)> {
    let entries: Vec<(i32, i32, Vec<u8>)> = value.try_clone().ok()?.try_into().ok()?;
    let valid: Vec<_> = entries
        .into_iter()
        .filter(|(w, h, raw)| *w > 0 && *h > 0 && (*w as usize).checked_mul(*h as usize).and_then(|n| n.checked_mul(4)) == Some(raw.len()))
        .collect();
    let (w, h, raw) = valid
        .iter()
        .filter(|(w, h, _)| (*w).min(*h) >= TARGET_ICON_PX)
        .min_by_key(|(w, h, _)| (*w).min(*h))
        .or_else(|| valid.iter().max_by_key(|(w, h, _)| (*w).min(*h)))?;
    let mut rgba = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
    }
    Some((*w as u32, *h as u32, rgba))
}

fn pixmap_image(value: Option<&OwnedValue>) -> Option<Image> {
    let (w, h, rgba) = decode_argb_pixmap(value?)?;
    Some(Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h)))
}

fn load_named_icon(key: String, name: String, theme_path: String, attention: bool) {
    if name.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let Some(loaded) = icon_theme::find(&name, ICON_PX, Some(Path::new(&theme_path))).and_then(|p| icon_theme::decode_file(&p, ICON_MAX_PX)) else {
            return;
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(img) = loaded.into_image() else { return };
            let updated = with(|h| {
                let it = h.items.iter_mut().find(|i| i.key == key)?;
                if *(if attention { &it.attention_icon_name } else { &it.icon_name }) != name {
                    return None;
                }
                *(if attention { &mut it.named_attention_icon } else { &mut it.named_icon }) = Some(img);
                Some(())
            });
            if updated.is_some() {
                sync_model();
            }
        });
    });
}

// ── Per-item lifecycle & signal watcher ───────────────────────────────────────

/// Applies changed properties; returns `(reload_main, reload_attention)`.
fn apply_props(it: &mut Item, props: &HashMap<String, OwnedValue>) -> (bool, bool) {
    if let Some(v) = bus::get(props, "Id") {
        it.id = v;
    }
    if let Some(v) = bus::get(props, "Title") {
        it.title = v;
    }
    if let Some(Value::Structure(s)) = props.get("ToolTip").map(|v| &**v) {
        it.tooltip_title = match s.fields().get(2) {
            Some(Value::Str(t)) => t.to_string(),
            _ => String::new(),
        };
    }
    if let Some(v) = bus::get(props, "Status") {
        it.status = v;
    }
    let tp_changed = bus::get::<String>(props, "IconThemePath").is_some_and(|v| std::mem::replace(&mut it.icon_theme_path, v) != it.icon_theme_path);
    let set_icon = |k, name: &mut String, img: &mut Option<Image>| {
        bus::get::<String>(props, k).is_some_and(|v| {
            let diff = v != *name;
            if diff {
                (*name, *img) = (v, None);
            }
            diff
        })
    };
    let main_changed = set_icon("IconName", &mut it.icon_name, &mut it.named_icon) || tp_changed;
    let attn_changed = set_icon("AttentionIconName", &mut it.attention_icon_name, &mut it.named_attention_icon) || tp_changed;
    if let Some(v) = props.get("IconPixmap") {
        it.pixmap_icon = pixmap_image(Some(v));
    }
    if let Some(v) = props.get("AttentionIconPixmap") {
        it.pixmap_attention_icon = pixmap_image(Some(v));
    }
    if let Some(v) = bus::text(props, "Menu") {
        it.menu_path = v;
    }
    if let Some(v) = bus::get(props, "ItemIsMenu") {
        it.item_is_menu = v;
    }
    (main_changed, attn_changed)
}

fn drop_watcher_key(key: &str) {
    if let Some(data) = with(|h| h.watcher_data.clone()) {
        data.lock().unwrap().items.retain(|k| k != key);
    }
}

fn unregister_item(key: &str) {
    let norm = parse_sni_service(key, "").map(|(b, p)| format!("{b}{p}"));
    let Some((removed_key, emit)) = with(|h| {
        let idx = h.items.iter().position(|i| i.key == key || norm.as_deref() == Some(i.key.as_str()))?;
        Some((h.items.remove(idx).key, h.watcher_data.is_some()))
    }) else {
        return;
    };
    sync_model();
    if tray_menu::current_item_key() == removed_key {
        panels::close();
    }
    if emit {
        drop_watcher_key(&removed_key);
        let _ = slint::spawn_local(async move {
            if let Ok(conn) = bus::session().await
                && let Ok(e) = SignalEmitter::new(&conn, WATCHER_PATH)
            {
                let _ = Watcher::status_notifier_item_unregistered(&e, &removed_key).await;
            }
        });
    }
}

fn register_item(key: String, bus_name: String, known_owner: String, path: String) {
    if with(|h| h.items.iter().any(|i| i.key == key)) {
        return;
    }
    let _ = slint::spawn_local(async move {
        let Ok(conn) = bus::session().await else { return drop_watcher_key(&key) };
        let owner = if known_owner.starts_with(':') {
            known_owner
        } else if bus_name.starts_with(':') {
            bus_name.clone()
        } else {
            match within(TIMEOUT, bus::owner(&conn, &bus_name)).await {
                Some(Ok(o)) => o,
                _ => return drop_watcher_key(&key),
            }
        };
        let (iface, props) = match within(TIMEOUT, bus::properties(&conn, &owner, &path, SNI_KDE)).await {
            Some(Ok(p)) => (SNI_KDE, p),
            _ => match within(TIMEOUT, bus::properties(&conn, &owner, &path, SNI_FDO)).await {
                Some(Ok(p)) => (SNI_FDO, p),
                _ => return drop_watcher_key(&key),
            },
        };
        let mut item = Item { key: key.clone(), owner: owner.clone(), path: path.clone(), iface, status: "Active".into(), ..Default::default() };
        apply_props(&mut item, &props);
        let (icon_name, attn_name, tp) = (item.icon_name.clone(), item.attention_icon_name.clone(), item.icon_theme_path.clone());
        let added = with(|h| {
            if h.items.iter().any(|i| i.key == key) {
                return false;
            }
            if let Some(data) = &h.watcher_data {
                data.lock().unwrap().add_item(&key);
            }
            h.items.push(item);
            true
        });
        if !added {
            return;
        }
        sync_model();
        load_named_icon(key.clone(), icon_name, tp.clone(), false);
        load_named_icon(key.clone(), attn_name, tp, true);
        let watch = watch_item(conn, key.clone(), bus_name, owner, path, iface);
        with(|h| {
            if let Some(item) = h.items.iter_mut().find(|i| i.key == key) {
                item._watch = Some(watch);
            }
        });
    });
}

fn watch_item(conn: Connection, key: String, bus_name: String, owner: String, path: String, iface: &'static str) -> Task {
    crate::core::spawn(async move {
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(sni) = bus::signals(&conn, move |r| r.sender(sender)?.path(at)?.interface(iface)).await else { return };
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(props) = bus::signals(&conn, move |r| bus::changes(r.sender(sender)?.path(at)?)).await else { return };
        let vanished = |name: String| bus::signals(&conn, move |r| bus::owners(r)?.arg(0, name)?.arg(2, ""));
        let Ok(gone1) = vanished(owner.clone()).await else { return };
        let gone2 = if bus_name != owner { vanished(bus_name.clone()).await.ok() } else { None };
        let mut events = sni.or(props).or(gone1);
        let mut gone2 = gone2;

        loop {
            let next = futures_lite::future::or(events.next(), async {
                match &mut gone2 {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            })
            .await;
            let Some(Ok(msg)) = next else { break };
            if bus::new_owner(&msg).is_some() {
                unregister_item(&key);
                break;
            }
            let header = msg.header();
            let member = header.member().map(|m| m.as_str()).unwrap_or("");
            if member == "PropertiesChanged" {
                if let Some((ci, changed)) = bus::changed(&msg)
                    && ci == iface
                {
                    apply_delta(&key, &changed);
                }
                continue;
            }
            let mut delta: HashMap<String, OwnedValue> = HashMap::new();
            match member {
                "NewStatus" => {
                    if let Ok(s) = msg.body().deserialize::<String>() {
                        delta.insert("Status".into(), Value::from(s).try_to_owned().unwrap());
                    }
                }
                "NewTitle" | "NewToolTip" => {
                    let prop = if member == "NewTitle" { "Title" } else { "ToolTip" };
                    if let Some(Ok(v)) = within(TIMEOUT, bus::property::<OwnedValue>(&conn, &owner, &path, iface, prop)).await {
                        delta.insert(prop.into(), v);
                    }
                }
                "NewIcon" | "NewAttentionIcon" => {
                    let names: &[&str] =
                        if member == "NewAttentionIcon" { &["AttentionIconName", "AttentionIconPixmap"] } else { &["IconThemePath", "IconName", "IconPixmap"] };
                    for &n in names {
                        if let Some(Ok(v)) = within(TIMEOUT, bus::property::<OwnedValue>(&conn, &owner, &path, iface, n)).await {
                            delta.insert(n.into(), v);
                        }
                    }
                }
                _ => {}
            }
            if !delta.is_empty() {
                apply_delta(&key, &delta);
            }
        }
    })
}

fn apply_delta(key: &str, changed: &HashMap<String, OwnedValue>) {
    let work = with(|h| {
        let it = h.items.iter_mut().find(|i| i.key == key)?;
        let (main_changed, attn_changed) = apply_props(it, changed);
        Some((
            main_changed.then(|| (it.icon_name.clone(), it.icon_theme_path.clone())),
            attn_changed.then(|| (it.attention_icon_name.clone(), it.icon_theme_path.clone())),
        ))
    });
    if let Some((main, attn)) = work {
        sync_model();
        if let Some((n, tp)) = main {
            load_named_icon(key.to_string(), n, tp, false);
        }
        if let Some((n, tp)) = attn {
            load_named_icon(key.to_string(), n, tp, true);
        }
    }
}

// ── Actions ───────────────────────────────────────────────────────────────────

fn tell_item<B: serde::Serialize + zbus::zvariant::DynamicType + 'static>(key: &str, method: &'static str, body: B) {
    let Some((owner, path, iface)) = with(|h| h.items.iter().find(|i| i.key == key).map(|i| (i.owner.clone(), i.path.clone(), i.iface))) else { return };
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await {
            let _ = bus::tell(&conn, &owner, &path, iface, method, &body).await;
        }
    });
}

fn open_item_menu(key: &str, screen: &str, x: f32) {
    if panels::showing() == "tray-menu" && tray_menu::current_item_key() == key {
        return panels::close();
    }
    let info = with(|h| {
        h.items.iter().find(|i| i.key == key).map(|i| (i.owner.clone(), i.menu_path.clone(), i.icon_theme_path.clone(), i.label().to_string(), i.has_menu()))
    });
    let Some((owner, menu_path, tp, title, has_menu)) = info else { return };
    if has_menu {
        tray_menu::open_for(key.to_string(), owner, menu_path, tp, title);
        panels::open_at("tray-menu", screen, Some(x));
    } else {
        tell_item(key, "ContextMenu", (0i32, 0i32));
    }
}

fn activate_item(key: &str, screen: &str, x: f32) {
    let info = with(|h| h.items.iter().find(|i| i.key == key).map(|i| (i.owner.clone(), i.path.clone(), i.iface, i.item_is_menu, i.has_menu())));
    let Some((owner, path, iface, only_menu, has_menu)) = info else { return };
    if only_menu && has_menu {
        return open_item_menu(key, screen, x);
    }
    panels::close();
    let (key, screen) = (key.to_string(), screen.to_string());
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await
            && !matches!(within(TIMEOUT, bus::call::<()>(&conn, &owner, &path, iface, "Activate", &(0i32, 0i32))).await, Some(Ok(())))
            && has_menu
            && panels::showing().is_empty()
        {
            open_item_menu(&key, &screen, x);
        }
    });
}

// ── Hidden apps ───────────────────────────────────────────────────────────────

pub fn strip_status_icon_suffix(id: &str) -> &str {
    id.rsplit_once("_status_icon_").filter(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).map_or(id, |(p, _)| p)
}

fn app_open_in(app: &App, clients: &serde_json::Value) -> bool {
    clients
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["class"].as_str())
        .any(|c| (!app.id.is_empty() && c.eq_ignore_ascii_case(&app.id)) || (!app.wm_class.is_empty() && c.eq_ignore_ascii_case(&app.wm_class)))
}

fn tray_candidates() -> Vec<(String, String)> {
    with(|h| h.items.iter().map(|i| (strip_status_icon_suffix(&i.id).to_string(), i.title.clone())).collect())
}

pub async fn is_hidden_app(app: &App) -> bool {
    if !hyprland::running() {
        return false;
    }
    let in_tray = tray_candidates().iter().any(|(id, title)| {
        let eq = |s: &str| {
            !s.is_empty()
                && (s.eq_ignore_ascii_case(&app.id) || (!app.wm_class.is_empty() && s.eq_ignore_ascii_case(&app.wm_class)) || s.eq_ignore_ascii_case(&app.name))
        };
        eq(id) || eq(title)
    });
    in_tray && !app_open_in(app, &hyprland::json("clients").await)
}

pub fn hidden_apps(apps: &[App], clients: &serde_json::Value) -> Vec<usize> {
    let mut found = Vec::new();
    for (id, title) in tray_candidates() {
        if let Some(index) = apps::match_entry(apps, &id).or_else(|| apps::match_entry(apps, &title))
            && !found.contains(&index)
            && !app_open_in(&apps[index], clients)
        {
            found.push(index);
        }
    }
    found
}

// ── Startup & IPC ─────────────────────────────────────────────────────────────

fn register_external(service: &str) {
    if let Some((bus, path)) = parse_sni_service(service, "") {
        register_item(format!("{bus}{path}"), bus, String::new(), path);
    }
}

async fn join_watcher(conn: &Connection, host: &str) {
    let _ = bus::tell(conn, WATCHER_NAME, WATCHER_PATH, WATCHER_IFACE, "RegisterStatusNotifierHost", &(host,)).await;
    if let Ok(items) = bus::property::<Vec<String>>(conn, WATCHER_NAME, WATCHER_PATH, WATCHER_IFACE, "RegisteredStatusNotifierItems").await {
        for service in items {
            register_external(&service);
        }
    }
}

async fn run_service() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    conn.request_name(host_name.as_str()).await?;
    let data = Arc::new(Mutex::new(WatcherData::default()));
    conn.object_server().at(WATCHER_PATH, Watcher { data: data.clone() }).await?;

    let (mut owner, mut changes) = bus::Owner::follow(&conn, WATCHER_NAME).await?;
    if bus::queue_name(&conn, WATCHER_NAME).await? == RequestNameReply::InQueue {
        let mut items = bus::signals(&conn, |r| r.sender(WATCHER_NAME)?.path(WATCHER_PATH)?.interface(WATCHER_IFACE)).await?;
        join_watcher(&conn, &host_name).await;
        while let Some(msg) = bus::next_owned(&mut changes, std::slice::from_mut(&mut items)).await {
            if !owner.heard(&msg) {
                continue;
            }
            if let Some((_, name)) = bus::new_owner(&msg) {
                if conn.unique_name().is_some_and(|ours| ours.as_str() == name) {
                    break;
                }
                if !name.is_empty() {
                    join_watcher(&conn, &host_name).await;
                }
            } else if let Ok(service) = msg.body().deserialize::<String>() {
                match msg.header().member().map(|m| m.as_str()) {
                    Some("StatusNotifierItemRegistered") => register_external(&service),
                    Some("StatusNotifierItemUnregistered") => unregister_item(&service),
                    _ => {}
                }
            }
        }
    }

    with(|h| {
        let mut watcher = data.lock().unwrap();
        h.items.iter().for_each(|item| {
            watcher.add_item(&item.key);
        });
        h.watcher_data = Some(data.clone());
    });
    Watcher::status_notifier_host_registered(&SignalEmitter::new(&conn, WATCHER_PATH)?).await
}

fn handle_ipc(args: &str) -> String {
    let mut p = args.split_whitespace();
    let centered = || {
        let screen = hyprland::focused_monitor();
        let x = crate::bar::rect(&screen).2 / 2.0;
        (screen, x)
    };
    match (p.next().unwrap_or("list"), p.next()) {
        ("list", _) => with(|h| {
            h.items
                .iter()
                .map(|i| format!("{}\t{}\t{}\t{}\t{}", i.key, i.id, i.label(), i.status, if i.has_menu() { &i.menu_path } else { "-" }))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        ("activate", Some(k)) => {
            let (s, x) = centered();
            activate_item(k, &s, x);
            "ok".into()
        }
        ("menu", Some(k)) => {
            let (s, x) = centered();
            open_item_menu(k, &s, x);
            "ok".into()
        }
        ("secondary", Some(k)) => {
            tell_item(k, "SecondaryActivate", (0i32, 0i32));
            "ok".into()
        }
        ("scroll", Some(k)) if let Some(d) = p.next().and_then(|d| d.parse::<i32>().ok()) => {
            tell_item(k, "Scroll", (d, p.next().unwrap_or("vertical").to_string()));
            "ok".into()
        }
        ("activate", None) => "error: tray activate KEY".into(),
        ("secondary", None) => "error: tray secondary KEY".into(),
        ("menu", None) => "error: tray menu KEY".into(),
        ("scroll", _) => "error: tray scroll KEY DELTA [vertical|horizontal]".into(),
        (other, _) => format!("error: unknown tray command: {other}"),
    }
}

pub fn start() {
    let (items, menu) = (MODEL.with(Rc::clone), tray_menu::model());
    windows::publish("tray.actions", move |w| {
        crate::slint_set!(w.global::<crate::Tray>(),
            set_items => ModelRc::from(items.clone()), set_menu_entries => ModelRc::from(menu.clone()),
            on_activate => |k, s, x| activate_item(&k, &s, x),
            on_secondary_activate => |k| tell_item(&k, "SecondaryActivate", (0i32, 0i32)),
            on_open_menu => |k, s, x| open_item_menu(&k, &s, x),
            on_scroll => |k, d, o| tell_item(&k, "Scroll", (d, o.to_string())),
            on_menu_click => tray_menu::click, on_menu_back => tray_menu::back,
        );
    });
    panels::register("tray-menu", |shown| {
        if !shown {
            tray_menu::close();
        }
    });
    ipc::register("tray", "[list|activate KEY|secondary KEY|scroll KEY DELTA [orient]|menu KEY]", handle_ipc);
    let _ = slint::spawn_local(async {
        if let Err(e) = run_service().await {
            eprintln!("speshell: tray: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sni_service_pixmap_and_electron_id() {
        assert_eq!(parse_sni_service("/StatusNotifierItem", ":1.42"), Some((":1.42".into(), "/StatusNotifierItem".into())));
        assert_eq!(
            parse_sni_service("org.kde.StatusNotifierItem-12-1", ":1.42"),
            Some(("org.kde.StatusNotifierItem-12-1".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(parse_sni_service("/StatusNotifierItem", ""), None);
        assert_eq!(strip_status_icon_suffix("discord_status_icon_1"), "discord");
        assert_eq!(strip_status_icon_suffix("nm-applet"), "nm-applet");

        let small: Vec<u8> = [0xFF, 0x10, 0x20, 0x30].repeat(4);
        let big: Vec<u8> = [0x80, 0xAA, 0xBB, 0xCC].repeat(40 * 40);
        let arr = OwnedValue::try_from(Value::from(vec![(2i32, 2i32, small), (40i32, 40i32, big)])).unwrap();
        let (w, h, rgba) = decode_argb_pixmap(&arr).unwrap();
        assert_eq!((w, h, &rgba[..4]), (40, 40, &[0xAA, 0xBB, 0xCC, 0x80][..]));
    }
}
