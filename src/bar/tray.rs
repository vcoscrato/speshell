//! System tray: `org.kde.StatusNotifierWatcher` server + `StatusNotifierItem` host,
//! per-item signal subscriptions, ARGB32 pixmap & icon theme resolution, dbusmenu dropdowns,
//! and hidden-app detection. The drives (drives.rs) stand before the apps, with menus of Speshell's own.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{cell::RefCell, path::Path, rc::Rc, time::Duration};

use i_slint_core::graphics::{ImageInner, SharedImageBuffer};
use image::{RgbaImage, imageops};
use serde::Serialize;
use slint::{Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use zbus::{
    Connection,
    fdo::RequestNameReply,
    interface,
    object_server::SignalEmitter,
    zvariant::{DynamicType, OwnedValue, Value},
};

use crate::bar::{
    dashboard, panels,
    tray_menu::{self, Menu},
};
use crate::core::{
    Task,
    apps::{self, App},
    bus, compositor, icon_theme, ipc,
    pictures::Decoded,
    windows, within,
};
use crate::drives;
use crate::{PanelName, TrayItemData};

/// Its name on the bus and its interface.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const SNI_KDE: &str = "org.kde.StatusNotifierItem";
const SNI_FDO: &str = "org.freedesktop.StatusNotifierItem";
pub(super) const TIMEOUT: Duration = Duration::from_secs(2);
/// Twice the size the bar shows, for sharp icons on a scaled display.
const SHOWN_PX: u32 = 36;
pub(super) const ICON_PX: u32 = 24;
pub(super) const ICON_MAX_PX: u32 = 64;

// ── org.kde.StatusNotifierWatcher ─────────────────────────────────────────────

/// Its items are the host's. The connection runs on the shell's loop, so it reads them there.
struct Watcher;

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(&self, #[zbus(header)] header: zbus::message::Header<'_>, service: String) {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        if let Some((bus_name, path)) = parse_sni_service(&service, &sender) {
            register_item(bus_name, sender, path);
        }
    }

    async fn register_status_notifier_host(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>, _service: String) {
        let _ = Self::status_notifier_host_registered(&emitter).await;
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        with(|h| h.items.iter().map(|i| i.key.clone()).collect())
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

/// Tells other hosts of an item that came or left, while Speshell is the watcher.
fn announce(key: String, came: bool) {
    if !with(|h| h.watching) {
        return;
    }
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await
            && let Ok(emitter) = SignalEmitter::new(&conn, WATCHER_PATH)
        {
            let _ = if came {
                Watcher::status_notifier_item_registered(&emitter, &key).await
            } else {
                Watcher::status_notifier_item_unregistered(&emitter, &key).await
            };
        }
    });
}

// ── Host state ────────────────────────────────────────────────────────────────

/// Where an item, or its menu, is on the bus.
#[derive(Clone, Default)]
pub(super) struct Address {
    pub owner: String,
    pub path: String,
    pub iface: &'static str,
}

/// An app's icon, ready to show.
#[derive(Clone, Default)]
pub struct Picture {
    pub image: Image,
    /// Drawn in one ink, for the theme's to take its place.
    pub inked: bool,
}

#[derive(Default)]
struct Icon {
    name: String,
    named: Option<Picture>,
    pixmap: Option<Picture>,
    pixmap_hash: Option<u64>,
}

impl Icon {
    fn picture(&self) -> Option<&Picture> {
        self.named.as_ref().or(self.pixmap.as_ref())
    }
}

#[derive(Default)]
struct Item {
    key: String,
    at: Address,
    id: String,
    title: String,
    tooltip_title: String,
    status: String,
    icon_theme_path: String,
    /// The usual icon, and the one that asks for attention, as `ICONS` names them.
    icons: [Icon; 2],
    menu_path: String,
    item_is_menu: bool,
    /// The app has no `Activate`.
    no_activate: bool,
    _watch: Option<Task>,
}

/// The properties of an item's icons: the name and the picture of each.
const ICONS: [(&str, &str); 2] = [("IconName", "IconPixmap"), ("AttentionIconName", "AttentionIconPixmap")];

impl Item {
    fn label(&self) -> &str {
        [&self.tooltip_title, &self.title, &self.id].into_iter().find(|s| !s.is_empty()).map_or("System tray icon", String::as_str)
    }

    fn has_menu(&self) -> bool {
        !self.menu_path.is_empty() && self.menu_path != "/NO_DBUSMENU"
    }

    fn to_row(&self) -> TrayItemData {
        let [usual, attention] = &self.icons;
        let asks = self.status == "NeedsAttention";
        let Picture { image, inked } = attention.picture().filter(|_| asks).or_else(|| usual.picture()).cloned().unwrap_or_default();
        TrayItemData { key: self.key.as_str().into(), label: self.label().into(), icon: image, inked }
    }
}

#[derive(Default)]
struct Host {
    items: Vec<Item>,
    /// Whether Speshell is the watcher that apps register with, not a client of another's.
    watching: bool,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
    static MODEL: Rc<VecModel<TrayItemData>> = Rc::new(VecModel::default());
}
fn with<T>(f: impl FnOnce(&mut Host) -> T) -> T {
    HOST.with_borrow_mut(f)
}

/// What `f` takes from the item `key`, if it is still there.
fn of_item<T>(key: &str, f: impl FnOnce(&mut Item) -> T) -> Option<T> {
    with(|h| h.items.iter_mut().find(|i| i.key == key).map(f))
}

fn sync_model() {
    let mut rows = drives::items();
    with(|h| rows.extend(h.items.iter().filter(|i| i.status != "Passive").map(Item::to_row)));
    MODEL.with(|m| crate::components::sync_rows(m, rows));
}

// ── Icons ─────────────────────────────────────────────────────────────────────

fn best_argb_pixmap(value: &OwnedValue) -> Option<(u32, u32, Vec<u8>)> {
    let entries: Vec<(i32, i32, Vec<u8>)> = value.try_clone().ok()?.try_into().ok()?;
    let (w, h, raw) = entries
        .into_iter()
        .filter(|(w, h, raw)| *w > 0 && *h > 0 && (*w as usize).checked_mul(*h as usize).and_then(|n| n.checked_mul(4)) == Some(raw.len()))
        .min_by_key(|(w, h, _)| {
            let s = (*w).min(*h);
            (s < SHOWN_PX as i32, if s >= SHOWN_PX as i32 { s } else { -s })
        })?;
    Some((w as u32, h as u32, raw))
}

fn argb_to_rgba(raw: &[u8]) -> Vec<u8> {
    raw.as_chunks::<4>().0.iter().flat_map(|p| [p[1], p[2], p[3], p[0]]).collect()
}

fn update_pixmap(icon: &mut Icon, value: &OwnedValue) {
    let Some((w, h, raw)) = best_argb_pixmap(value) else { return (icon.pixmap_hash, icon.pixmap) = (None, None) };
    let mut hasher = DefaultHasher::new();
    (w, h, raw.as_slice()).hash(&mut hasher);
    let digest = hasher.finish();
    if icon.pixmap_hash.replace(digest) != Some(digest) {
        icon.pixmap = picture(&Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&argb_to_rgba(&raw), w, h)), SHOWN_PX);
    }
}

/// An app's icon at `px` pixels, without the empty margin around it. Apps draw their gray icons for
/// a dark panel or a light one: those become the shape of their main tone, light or dark, with the
/// other cut out, to be drawn in the theme's ink. None for an empty icon.
pub fn picture(icon: &Image, px: u32) -> Option<Picture> {
    let pixels = match <&ImageInner>::from(icon).render_to_buffer(Some([px * 2, px * 2].into()))? {
        SharedImageBuffer::RGBA8Premultiplied(drawn) => drawn,
        _ => icon.to_rgba8_premultiplied()?,
    };
    let mut pixels = RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.as_bytes().to_vec())?;
    let light = |[r, g, b, _]: [u8; 4]| (r as u64 + g as u64 + b as u64) / 3;
    let (mut opaque, mut lit, mut colorful) = (0, 0, 0);
    for p in pixels.pixels() {
        let ([r, g, b, _], a) = (p.0, p.0[3] as u64);
        opaque += a;
        lit += light(p.0);
        if (r.max(g).max(b) - r.min(g).min(b)) as u64 * 6 > a {
            colorful += a;
        }
    }
    let inked = colorful * 50 < opaque;
    if inked {
        let tone = |p: [u8; 4]| if lit * 2 >= opaque { light(p) } else { (p[3] as u64).saturating_sub(light(p)) };
        let main = pixels.pixels().filter(|p| tone(p.0) * 2 >= p.0[3] as u64).fold((0, 0), |(t, a), p| (t + tone(p.0), a + p.0[3] as u64));
        for p in pixels.pixels_mut() {
            p.0 = [(tone(p.0) * main.1 / main.0.max(1)).min(255) as u8; 4];
        }
    }
    // Its middle stays, and a small mark, such as a dot, stays small.
    let (w, h) = pixels.dimensions();
    let reach = |at: u32, of: u32| (at * 2 + 1).abs_diff(of) + 1;
    let filled = pixels.enumerate_pixels().filter(|(.., p)| p.0[3] >= 32).map(|(x, y, _)| reach(x, w).max(reach(y, h))).max()?;
    let side = filled.max(w.max(h) * 3 / 4);
    let mut square = RgbaImage::new(side, side);
    imageops::replace(&mut square, &pixels, (side as i64 - w as i64) / 2, (side as i64 - h as i64) / 2);
    let shown = imageops::resize(&square, px, px, imageops::FilterType::Triangle);
    Some(Picture { image: Image::from_rgba8_premultiplied(SharedPixelBuffer::clone_from_slice(shown.as_raw(), px, px)), inked })
}

/// Loads the item's named icon `which`, unless it has another name by then.
fn load_icon(item: &Item, which: usize) {
    let (key, name, theme_path) = (item.key.clone(), item.icons[which].name.clone(), item.icon_theme_path.clone());
    if name.is_empty() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let wanted = name.clone();
        let loaded = blocking::unblock(move || icon_theme::load(&wanted, ICON_PX, Some(Path::new(&theme_path)), ICON_MAX_PX)).await;
        let Some(picture) = loaded.and_then(Decoded::into_image).and_then(|i| picture(&i, SHOWN_PX)) else { return };
        let icon = |i: &mut Item| {
            let icon = &mut i.icons[which];
            icon.name == name && {
                icon.named = Some(picture);
                true
            }
        };
        if of_item(&key, icon) == Some(true) {
            sync_model();
        }
    });
}

// ── Per-item lifecycle & signal watcher ───────────────────────────────────────

/// Takes in changed properties, and loads the icons they name.
fn apply_props(it: &mut Item, props: &bus::Props) {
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
    if let Some(v) = bus::text(props, "Menu") {
        it.menu_path = v;
    }
    if let Some(v) = bus::get(props, "ItemIsMenu") {
        it.item_is_menu = v;
    }
    let moved = bus::get::<String>(props, "IconThemePath").is_some_and(|v| std::mem::replace(&mut it.icon_theme_path, v) != it.icon_theme_path);
    for (which, (name, pixmap)) in ICONS.into_iter().enumerate() {
        let icon = &mut it.icons[which];
        if let Some(v) = props.get(pixmap) {
            update_pixmap(icon, v);
        }
        let renamed = bus::get::<String>(props, name).filter(|v| *v != icon.name);
        let load = moved || renamed.is_some();
        if let Some(name) = renamed {
            (icon.name, icon.named) = (name, None);
        }
        if load {
            load_icon(it, which);
        }
    }
}

fn unregister_item(key: &str) {
    if with(|h| h.items.extract_if(.., |i| i.key == key).count()) == 0 {
        return;
    }
    sync_model();
    // It may name the item.
    super::tooltip::hide();
    leave(key);
    announce(key.to_string(), false);
}

/// Closes an item's menu, if it is the one that shows.
pub fn leave(key: &str) {
    if tray_menu::current_item_key() == key {
        panels::back();
    }
}

// ── Drives ────────────────────────────────────────────────────────────────────

/// Shows the drives as they are now, and the menu of the one whose menu is open.
pub fn drives_changed() {
    let shown = MODEL.with(|m| m.row_count());
    sync_model();
    if MODEL.with(|m| m.row_count()) < shown {
        super::tooltip::hide();
    }
    let open = tray_menu::current_item_key();
    if drives::owns(&open) {
        match drives::menu(&open) {
            Some(_) if tray_menu::asks() => {}
            Some((title, entries)) => tray_menu::show_own(open, title, entries),
            None => leave(&open),
        }
    }
}

/// Has an item's menu open, on the screen in use if it isn't yet.
pub fn open(key: &str) {
    if tray_menu::current_item_key() == key {
        return;
    }
    open_item_menu(key, &compositor::focused_output(), None);
}

/// Has a drive's menu, while it shows, ask for its password instead.
pub fn ask(key: &str, title: &str, note: &str) {
    if tray_menu::current_item_key() == key {
        tray_menu::ask(title, note);
    }
}

/// Reads and follows the item at `path` of `bus_name`, whose owner is `known_owner` where that is known.
fn register_item(bus_name: String, known_owner: String, path: String) {
    let key = format!("{bus_name}{path}");
    if of_item(&key, |_| ()).is_some() {
        return;
    }
    let _ = slint::spawn_local(async move {
        let Ok(conn) = bus::session().await else { return };
        let owner = if known_owner.starts_with(':') {
            known_owner
        } else if bus_name.starts_with(':') {
            bus_name.clone()
        } else {
            let Some(Ok(owner)) = within(TIMEOUT, bus::owner(&conn, &bus_name)).await else { return };
            owner
        };
        let mut found = None;
        for iface in [SNI_KDE, SNI_FDO] {
            if let Some(Ok(props)) = within(TIMEOUT, bus::properties(&conn, &owner, &path, iface)).await {
                found = Some((iface, props));
                break;
            }
        }
        let Some((iface, props)) = found else { return };
        if of_item(&key, |_| ()).is_some() {
            return;
        }
        let at = Address { owner, path, iface };
        let watch = watch_item(conn.clone(), key.clone(), bus_name, at.clone());
        let mut item = Item { key: key.clone(), at: at.clone(), status: "Active".into(), _watch: Some(watch), ..Default::default() };
        apply_props(&mut item, &props);
        with(|h| h.items.push(item));
        sync_model();
        announce(key.clone(), true);
        // Apps made with libayatana, such as Steam, have only a menu, and don't say so in ItemIsMenu.
        const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
        let about = within(TIMEOUT, bus::call::<String>(&conn, &at.owner, &at.path, INTROSPECTABLE, "Introspect", &())).await;
        if about.is_some_and(|xml| xml.is_ok_and(|xml| xml.contains(at.iface) && !xml.contains("\"Activate\"") && !xml.contains("'Activate'"))) {
            of_item(&key, |i| i.no_activate = true);
        }
    });
}

fn watch_item(conn: Connection, key: String, bus_name: String, Address { owner, path, iface }: Address) -> Task {
    crate::core::spawn(async move {
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(sni) = bus::signals(&conn, move |r| r.sender(sender)?.path(at)?.interface(iface)).await else { return };
        let (sender, at) = (owner.clone(), path.clone());
        let Ok(props) = bus::signals(&conn, move |r| bus::changes(r.sender(sender)?.path(at)?)).await else { return };
        let vanished = |name: String| bus::signals(&conn, move |r| bus::owners(r)?.arg(0, name)?.arg(2, ""));
        let Ok(mut gone) = vanished(owner.clone()).await else { return };
        let mut streams = vec![sni, props];
        if bus_name != owner {
            streams.extend(vanished(bus_name).await);
        }
        let read = async || within(TIMEOUT, bus::properties(&conn, &owner, &path, iface)).await;
        let take_in = |props: &bus::Props| {
            of_item(&key, |i| apply_props(i, props));
            sync_model();
        };
        // It may have gone, or changed, before this listened.
        match read().await {
            Some(Ok(all)) => take_in(&all),
            Some(Err(e)) if bus::no_one(&e) => return unregister_item(&key),
            _ => {}
        }
        while let Some(msg) = bus::next_owned(&mut gone, &mut streams).await {
            if bus::new_owner(&msg).is_some() {
                return unregister_item(&key);
            }
            let props = if let Some((of, changed)) = bus::changed(&msg) {
                if of != iface {
                    continue;
                }
                changed
            } else {
                // The item's own signals (NewIcon, NewStatus, …) say that something changed, not to what.
                let Some(Ok(all)) = read().await else { continue };
                all
            };
            take_in(&props);
        }
    })
}

// ── Actions ───────────────────────────────────────────────────────────────────

/// Calls an app, whatever it answers.
pub(super) fn tell(Address { owner, path, iface }: Address, method: &'static str, body: impl Serialize + DynamicType + 'static) {
    let _ = slint::spawn_local(async move {
        if let Ok(conn) = bus::session().await {
            let _ = bus::tell(&conn, &owner, &path, iface, method, &body).await;
        }
    });
}

fn tell_item(key: &str, method: &'static str, body: impl Serialize + DynamicType + 'static) {
    if let Some(at) = of_item(key, |i| i.at.clone()) {
        tell(at, method, body);
    }
}

fn open_item_menu(key: &str, screen: &str, x: Option<f32>) {
    if crate::lock::engaged() {
        return;
    }
    if panels::showing_on(PanelName::TrayMenu, screen) && tray_menu::current_item_key() == key {
        return panels::back();
    }
    if drives::owns(key) {
        if let Some((title, entries)) = drives::menu(key) {
            tray_menu::show_own(key.into(), title, entries);
            panels::open_at(PanelName::TrayMenu, screen, x);
        }
        return;
    }
    let menu = |i: &mut Item| {
        let menu = Menu { item: key.into(), owner: i.at.owner.clone(), path: i.menu_path.clone(), theme_path: i.icon_theme_path.clone() };
        i.has_menu().then(|| (menu, i.label().to_string()))
    };
    match of_item(key, menu) {
        Some(Some((menu, title))) => {
            tray_menu::open(menu, title);
            panels::open_at(PanelName::TrayMenu, screen, x);
        }
        // The app draws it, where the panels would cover it.
        Some(None) => {
            panels::close();
            tell_item(key, "ContextMenu", (0i32, 0i32));
        }
        None => {}
    }
}

fn activate_item(key: &str, screen: &str, x: Option<f32>) {
    if drives::owns(key) {
        return open_item_menu(key, screen, x);
    }
    let of = |i: &mut Item| (i.at.clone(), i.item_is_menu || i.no_activate, i.has_menu(), [strip_status_icon_suffix(&i.id).to_string(), i.title.clone()]);
    let Some((Address { owner, path, iface }, only_menu, has_menu, names)) = of_item(key, of) else { return };
    if only_menu && has_menu {
        return open_item_menu(key, screen, x);
    }
    let from_dashboard = dashboard::is_on(screen);
    // Its menu, should it come to that, has the keyboard if the panels have it now.
    let x = x.filter(|_| !(from_dashboard && dashboard::holds()));
    panels::close();
    let (left, notes) = (panels::state(), crate::notes::placed());
    let (key, screen) = (key.to_string(), screen.to_string());
    let _ = slint::spawn_local(async move {
        let Ok(conn) = bus::session().await else { return };
        if let Some(Ok(())) = within(TIMEOUT, bus::call::<()>(&conn, &owner, &path, iface, "Activate", &(0i32, 0i32))).await {
            // The compositor may not let the app come forward by itself. A sandboxed one is known by name only.
            let shown = match bus::pid(&conn, &owner).await {
                Ok(pid) => compositor::focus_process(pid).await,
                Err(_) => false,
            };
            if !shown {
                compositor::focus_app(&names).await;
            }
        } else if of_item(&key, |i| i.has_menu() && i.at.owner == owner) == Some(true)
            && panels::state() == left
            && crate::launcher::placed().is_none()
            && crate::notes::placed() == notes
            && !crate::lock::engaged()
        {
            if from_dashboard {
                dashboard::open(PanelName::None, &screen);
            }
            open_item_menu(&key, &screen, x);
        }
    });
}

// ── Hidden apps ───────────────────────────────────────────────────────────────

pub fn strip_status_icon_suffix(id: &str) -> &str {
    id.rsplit_once("_status_icon_").filter(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).map_or(id, |(p, _)| p)
}

fn app_open_in(app: &App, windows: &[compositor::Window]) -> bool {
    windows
        .iter()
        .map(|w| &w.app_id)
        .any(|c| (!app.id.is_empty() && c.eq_ignore_ascii_case(&app.id)) || (!app.wm_class.is_empty() && c.eq_ignore_ascii_case(&app.wm_class)))
}

fn tray_candidates() -> Vec<(String, String)> {
    with(|h| h.items.iter().map(|i| (strip_status_icon_suffix(&i.id).to_string(), i.title.clone())).collect())
}

pub async fn is_hidden_app(app: &App) -> bool {
    if !compositor::available() {
        return false;
    }
    let apps = apps::current().await;
    let names_it = |name: &str| apps::match_entry(&apps, name).is_some_and(|i| apps[i].id == app.id);
    let in_tray = tray_candidates().iter().any(|(id, title)| names_it(id) || names_it(title));
    in_tray && !app_open_in(app, &compositor::open_windows().await)
}

pub fn hidden_apps(apps: &[App], windows: &[compositor::Window]) -> Vec<usize> {
    let mut found = Vec::new();
    for (id, title) in tray_candidates() {
        if let Some(index) = apps::match_entry(apps, &id).or_else(|| apps::match_entry(apps, &title))
            && !found.contains(&index)
            && !app_open_in(&apps[index], windows)
        {
            found.push(index);
        }
    }
    found
}

// ── Startup & IPC ─────────────────────────────────────────────────────────────

fn register_external(service: &str) {
    if let Some((bus, path)) = parse_sni_service(service, "") {
        register_item(bus, String::new(), path);
    }
}

async fn join_watcher(conn: &Connection, host: &str) {
    let _ = bus::tell(conn, WATCHER, WATCHER_PATH, WATCHER, "RegisterStatusNotifierHost", &(host,)).await;
    if let Ok(items) = bus::property::<Vec<String>>(conn, WATCHER, WATCHER_PATH, WATCHER, "RegisteredStatusNotifierItems").await {
        for service in items {
            register_external(&service);
        }
    }
}

async fn run_service() -> zbus::Result<()> {
    let conn = bus::session().await?;
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    conn.request_name(host_name.as_str()).await?;
    conn.object_server().at(WATCHER_PATH, Watcher).await?;

    let (mut owner, mut changes) = bus::Owner::follow(&conn, WATCHER).await?;
    if bus::queue_name(&conn, WATCHER).await? == RequestNameReply::InQueue {
        let mut items = bus::signals(&conn, |r| r.sender(WATCHER)?.path(WATCHER_PATH)?.interface(WATCHER)).await?;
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
                    Some("StatusNotifierItemUnregistered") => {
                        if let Some((bus, path)) = parse_sni_service(&service, "") {
                            unregister_item(&format!("{bus}{path}"));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    with(|h| h.watching = true);
    Watcher::status_notifier_host_registered(&SignalEmitter::new(&conn, WATCHER_PATH)?).await
}

fn handle_ipc(args: &str) -> Option<String> {
    let mut p = args.split_whitespace();
    Some(match (p.next().unwrap_or("list"), p.next()) {
        ("list", _) => with(|h| {
            h.items
                .iter()
                .map(|i| format!("{}\t{}\t{}\t{}\t{}", i.key, i.id, i.label(), i.status, if i.has_menu() { &i.menu_path } else { "-" }))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        ("activate", Some(k)) => {
            activate_item(k, &compositor::focused_output(), None);
            "ok".into()
        }
        ("menu", Some(_)) if crate::lock::engaged() => crate::lock::REFUSAL.into(),
        ("menu", Some(k)) => {
            open_item_menu(k, &compositor::focused_output(), None);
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
        _ => return None,
    })
}

/// An item's menu, which only its icon opens.
pub const PANEL: panels::Panel = panels::Panel {
    name: PanelName::TrayMenu,
    id: "tray-menu",
    title: "",
    icon: "",
    description: "",
    words: "",
    available: || false,
    shown: |shown| {
        if !shown {
            tray_menu::close();
        }
    },
};

pub const COMMAND: ipc::Command =
    ipc::Command::new("tray", "[list | activate KEY | secondary KEY | scroll KEY DELTA [vertical|horizontal] | menu KEY]", handle_ipc);

pub fn start() {
    let (items, menu) = (MODEL.with(Rc::clone), tray_menu::model());
    windows::publish("tray.actions", move |w| {
        crate::slint_set!(w.global::<crate::Tray>(),
            set_items => ModelRc::from(items.clone()), set_menu_entries => ModelRc::from(menu.clone()),
            on_activate => |k, s, x| activate_item(&k, &s, Some(x)),
            on_secondary_activate => |k| tell_item(&k, "SecondaryActivate", (0i32, 0i32)),
            on_open_menu => |k, s, x| open_item_menu(&k, &s, Some(x)),
            on_scroll => |k, d, o| tell_item(&k, "Scroll", (d, o.to_string())),
            on_menu_click => tray_menu::click, on_menu_back => || { tray_menu::back(); },
            on_menu_answer => |text| drives::answer(&tray_menu::current_item_key(), text.into()),
        );
    });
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
        let (w, h, raw) = best_argb_pixmap(&arr).unwrap();
        assert_eq!((w, h, &argb_to_rgba(&raw)[..4]), (40, 40, &[0xAA, 0xBB, 0xCC, 0x80][..]));
    }
}
