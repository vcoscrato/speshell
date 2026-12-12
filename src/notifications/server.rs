//! org.freedesktop.Notifications on the session bus. The interface keeps no state: it numbers
//! what comes, reads its hints, and hands it to the service on the shell's loop, which says
//! back through the signals what became of each.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicU32, Ordering},
};

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use zbus::{
    fdo::RequestNameReply,
    interface,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Signature, Type},
};

use crate::core::bus;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Why a notification closed, as the spec numbers them.
#[derive(Clone, Copy)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

/// A notification's picture as it came: the pixels themselves, or where to find them.
pub enum Picture {
    /// image-data: straight RGBA or RGB rows, 8 bits a channel.
    Pixels { width: u32, height: u32, rowstride: usize, alpha: bool, data: Vec<u8> },
    /// image-path or app_icon: a file, a file:// URL, or an icon's name.
    Named(String),
}

/// What Notify brought.
pub struct Incoming {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// (key, label) pairs; "default" is a click on the notification itself.
    pub actions: Vec<(String, String)>,
    pub urgency: u8,
    /// Milliseconds on screen as asked: -1 the server's choice, 0 until dismissed.
    pub timeout: i32,
    pub desktop_entry: String,
    pub picture: Option<Picture>,
    pub app_icon: String,
    pub resident: bool,
    pub transient: bool,
}

struct Server {
    next: AtomicU32,
}

/// The longest app name, summary, body or action label taken; the rest is cut. Text the length of a book
/// would hold the loop for seconds each time a toast or the history laid it out.
const TEXT_MAX: usize = 4096;
/// The most image-data bytes taken, 4096 pixels square in RGBA; a bigger picture is dropped.
const PIXELS_MAX: usize = 4096 * 4096 * 4;

/// Notify's hints, read from the message straight into what the server uses. The others are
/// skipped unbuilt and image-data's bytes come as one slice: read as generic values, each
/// byte became a value of its own, and 16 MB of pixels took 2 GB and seconds of the loop.
#[derive(Default)]
struct Hints {
    urgency: Option<i64>,
    desktop_entry: Option<String>,
    image_data: Option<Picture>,
    image_path: Option<String>,
    icon_data: Option<Picture>,
    resident: bool,
    transient: bool,
}

impl Type for Hints {
    const SIGNATURE: &'static Signature = <HashMap<String, OwnedValue> as Type>::SIGNATURE;
}

impl<'de> Deserialize<'de> for Hints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(HintsVisitor)
    }
}

struct HintsVisitor;

impl<'de> Visitor<'de> for HintsVisitor {
    type Value = Hints;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("notification hints")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Hints, M::Error> {
        let mut h = Hints::default();
        while let Some(key) = map.next_key::<&str>()? {
            match key {
                "urgency" => h.urgency = map.next_value::<Hint>()?.int(),
                "desktop-entry" => h.desktop_entry = map.next_value::<Hint>()?.text(),
                "image-data" | "image_data" => h.image_data = h.image_data.or(map.next_value::<Hint>()?.picture()),
                "image-path" | "image_path" => h.image_path = h.image_path.or(map.next_value::<Hint>()?.text()),
                "icon_data" => h.icon_data = map.next_value::<Hint>()?.picture(),
                "resident" => h.resident = map.next_value::<Hint>()?.truth(),
                "transient" => h.transient = map.next_value::<Hint>()?.truth(),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(h)
    }
}

/// A hint's value, as far as the server reads one.
enum Hint {
    Int(i64),
    Bool(bool),
    Text(String),
    Picture(Option<Picture>),
    Other,
}

impl Hint {
    fn int(self) -> Option<i64> {
        match self {
            Hint::Int(n) => Some(n),
            _ => None,
        }
    }

    fn truth(self) -> bool {
        match self {
            Hint::Bool(b) => b,
            other => other.int().is_some_and(|n| n != 0),
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Hint::Text(s) => Some(s),
            _ => None,
        }
    }

    fn picture(self) -> Option<Picture> {
        match self {
            Hint::Picture(p) => p,
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Hint {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(HintVisitor)
    }
}

struct HintVisitor;

impl<'de> Visitor<'de> for HintVisitor {
    type Value = Hint;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a variant")
    }

    /// A variant comes as its signature, then its value.
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Hint, S::Error> {
        let signature: Signature = seq.next_element()?.ok_or_else(|| de::Error::invalid_length(0, &self))?;
        let hint = match signature {
            Signature::U8 => seq.next_element::<u8>()?.map(|n| Hint::Int(n.into())),
            Signature::I16 => seq.next_element::<i16>()?.map(|n| Hint::Int(n.into())),
            Signature::U16 => seq.next_element::<u16>()?.map(|n| Hint::Int(n.into())),
            Signature::I32 => seq.next_element::<i32>()?.map(|n| Hint::Int(n.into())),
            Signature::U32 => seq.next_element::<u32>()?.map(|n| Hint::Int(n.into())),
            Signature::I64 => seq.next_element::<i64>()?.map(Hint::Int),
            Signature::U64 => seq.next_element::<u64>()?.map(|n| Hint::Int(n as i64)),
            Signature::Bool => seq.next_element::<bool>()?.map(Hint::Bool),
            Signature::Str => seq.next_element::<String>()?.map(Hint::Text),
            ref s if s.to_string() == "(iiibiiay)" => seq.next_element::<ImageData>()?.map(|i| Hint::Picture(pixels(i))),
            _ => seq.next_element::<IgnoredAny>()?.map(|_| Hint::Other),
        };
        hint.ok_or_else(|| de::Error::invalid_length(1, &self))
    }
}

/// image-data's (iiibiiay): width, height, rowstride, has alpha, bits per sample, channels,
/// the bytes.
type ImageData = (i32, i32, i32, bool, i32, i32, Bytes);

/// Bytes copied from the message whole, or none past PIXELS_MAX.
struct Bytes(Option<Vec<u8>>);

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_bytes(BytesVisitor)
    }
}

struct BytesVisitor;

impl<'de> Visitor<'de> for BytesVisitor {
    type Value = Bytes;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("bytes")
    }

    fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Bytes, E> {
        Ok(Bytes((v.len() <= PIXELS_MAX).then(|| v.to_vec())))
    }
}

/// Only 8-bit RGB and RGBA rows that the bytes cover are taken.
fn pixels((width, height, rowstride, alpha, bits, channels, Bytes(data)): ImageData) -> Option<Picture> {
    let data = data?;
    let (width, height, rowstride) = (width as i64, height as i64, rowstride as i64);
    let want = if alpha { 4 } else { 3 };
    let ok = bits == 8
        && channels as i64 == want
        && width > 0
        && height > 0
        && rowstride >= width * want
        && data.len() as i64 >= rowstride * (height - 1) + width * want;
    ok.then_some(Picture::Pixels { width: width as u32, height: height as u32, rowstride: rowstride as usize, alpha, data })
}

/// `text` up to TEXT_MAX characters.
fn cut(mut text: String) -> String {
    if let Some((end, _)) = text.char_indices().nth(TEXT_MAX) {
        text.truncate(end);
    }
    text
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: Hints,
        expire_timeout: i32,
    ) -> u32 {
        // A replacement keeps its id, as the spec has it, whether or not it is still shown.
        let id = if replaces_id != 0 { replaces_id } else { self.next.fetch_add(1, Ordering::Relaxed).max(1) };
        let picture = hints.image_data.or_else(|| hints.image_path.filter(|p| !p.is_empty()).map(Picture::Named)).or(hints.icon_data);
        let incoming = Incoming {
            id,
            app: cut(app_name),
            summary: cut(summary),
            body: cut(body),
            actions: actions.as_chunks::<2>().0.iter().map(|p| (p[0].clone(), cut(p[1].clone()))).collect(),
            urgency: hints.urgency.unwrap_or(1).clamp(0, 2) as u8,
            timeout: expire_timeout,
            desktop_entry: hints.desktop_entry.unwrap_or_default(),
            picture,
            app_icon,
            resident: hints.resident,
            transient: hints.transient,
        };
        let _ = slint::invoke_from_event_loop(move || super::receive(incoming));
        id
    }

    async fn close_notification(&self, id: u32) {
        let _ = slint::invoke_from_event_loop(move || super::close_from_app(id));
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Speshell", "Speshell", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(emitter: &SignalEmitter<'_>, id: u32, activation_token: &str) -> zbus::Result<()>;
}

/// Serves the interface and asks for the name; another server holding it, this one waits
/// in line and takes over when it goes.
pub fn start() {
    let _ = slint::spawn_local(async {
        let result: zbus::Result<RequestNameReply> = async {
            let conn = bus::session().await?;
            conn.object_server().at(PATH, Server { next: AtomicU32::new(1) }).await?;
            conn.request_name_with_flags(NAME, Default::default()).await
        }
        .await;
        match result {
            Ok(RequestNameReply::InQueue) => eprintln!("speshell: another notification server runs; waiting for {NAME}"),
            Ok(_) => {}
            Err(e) => eprintln!("speshell: notification server: {e}"),
        }
    });
}

enum Signal {
    Closed(u32, Reason),
    Token(u32, String),
    Action(u32, String),
}

thread_local! {
    /// The signals to send, in order: an action before the close it causes.
    static QUEUE: RefCell<VecDeque<Signal>> = const { RefCell::new(VecDeque::new()) };
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

fn send(signals: impl IntoIterator<Item = Signal>) {
    QUEUE.with(|q| q.borrow_mut().extend(signals));
    if SENDING.replace(true) {
        return;
    }
    let _ = slint::spawn_local(async {
        let conn = bus::session().await.ok();
        let emitter = conn.as_ref().and_then(|c| SignalEmitter::new(c, PATH).ok());
        while let Some(signal) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
            let Some(e) = &emitter else { continue };
            let _ = match signal {
                Signal::Closed(id, reason) => Server::notification_closed(e, id, reason as u32).await,
                Signal::Token(id, token) => Server::activation_token(e, id, &token).await,
                Signal::Action(id, key) => Server::action_invoked(e, id, &key).await,
            };
        }
        SENDING.set(false);
    });
}

/// Tells the app its notification closed, and why.
pub fn closed(id: u32, reason: Reason) {
    send([Signal::Closed(id, reason)]);
}

/// Tells the app one of its actions was picked, after the token that lets it take the
/// focus when there is one; `close`, that the notification then closed, dismissed.
pub fn invoked(id: u32, key: String, token: Option<String>, close: bool) {
    send(token.map(|t| Signal::Token(id, t)).into_iter().chain([Signal::Action(id, key)]).chain(close.then_some(Signal::Closed(id, Reason::Dismissed))));
}
