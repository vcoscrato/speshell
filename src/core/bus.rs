//! The D-Bus connections the parts share, one to each bus, made when first asked for, and the
//! one way the parts use them: calls, properties, signals, and whose word a signal is. Their
//! messages are read on the shell's loop: zbus's executor is ticked by a task there, so no
//! thread waits on a bus.

use std::{
    cell::RefCell,
    collections::HashMap,
    task::{Poll, Waker},
    thread::LocalKey,
};

use futures_lite::StreamExt;
use zbus::{
    Connection, MatchRule, Message, MessageStream,
    connection::Builder,
    export::serde::{Serialize, de::DeserializeOwned},
    match_rule::Builder as RuleBuilder,
    proxy::{Builder as ProxyBuilder, CacheProperties},
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value},
};

use super::Task;

/// The bus itself, which says who owns a name.
pub const DRIVER: &str = "org.freedesktop.DBus";
pub const DRIVER_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// An object's properties on one of its interfaces.
pub type Props = HashMap<String, OwnedValue>;

/// What an ObjectManager holds: each object's interfaces with their properties.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// A match rule as it is being built: signals only, from `signals` and `follow`.
pub type Rule = RuleBuilder<'static>;

enum State {
    Idle,
    Connecting(Vec<Waker>),
    Ready(Result<Connection, String>),
}

thread_local! {
    static SESSION: RefCell<State> = const { RefCell::new(State::Idle) };
    static SYSTEM: RefCell<State> = const { RefCell::new(State::Idle) };
}

/// The session bus.
pub async fn session() -> zbus::Result<Connection> {
    shared(&SESSION, Builder::session).await
}

/// Serve a desktop name when it becomes free. zbus's default flags instead
/// request replacement of the current owner and refuse to queue.
pub async fn queue_name(conn: &Connection, name: &'static str) -> zbus::Result<zbus::fdo::RequestNameReply> {
    conn.request_name_with_flags(name, enumflags2::BitFlags::empty()).await
}

/// The isolated preview explicitly disables the system bus. Never fall back to
/// the session's system services when it does so.
pub fn system_enabled() -> bool {
    std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").is_none_or(|address| address != "unix:path=/dev/null")
}

/// The system bus.
pub async fn system() -> zbus::Result<Connection> {
    shared(&SYSTEM, Builder::system).await
}

async fn shared(bus: &'static LocalKey<RefCell<State>>, builder: fn() -> zbus::Result<Builder<'static>>) -> zbus::Result<Connection> {
    let first = bus.with(|s| {
        let mut s = s.borrow_mut();
        let idle = matches!(*s, State::Idle);
        if idle {
            *s = State::Connecting(Vec::new());
        }
        idle
    });
    if first {
        // Building runs the executor itself until the bus has said hello.
        let made = match builder() {
            Ok(b) => b.internal_executor(false).build().await.map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        if let Ok(conn) = &made {
            let conn = conn.clone();
            let _ = slint::spawn_local(async move {
                loop {
                    conn.executor().tick().await;
                }
            });
        }
        let waiting = bus.with(|s| std::mem::replace(&mut *s.borrow_mut(), State::Ready(made)));
        if let State::Connecting(wakers) = waiting {
            wakers.into_iter().for_each(Waker::wake);
        }
    }
    futures_lite::future::poll_fn(|cx| {
        bus.with(|s| match &mut *s.borrow_mut() {
            State::Ready(made) => Poll::Ready(made.clone().map_err(zbus::Error::Failure)),
            State::Connecting(wakers) => {
                wakers.push(cx.waker().clone());
                Poll::Pending
            }
            State::Idle => Poll::Ready(Err(zbus::Error::Failure("not connecting".into()))),
        })
    })
    .await
}

// ── Calls ──

/// Calls `method` and reads its reply as an `R`.
pub async fn call<R: DeserializeOwned + Type>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &(impl Serialize + DynamicType),
) -> zbus::Result<R> {
    conn.call_method(Some(dest), path, Some(iface), method, body).await?.body().deserialize()
}

/// Calls `method` without asking for a reply, as a click on a tray icon is passed on.
pub async fn tell(conn: &Connection, dest: &str, path: &str, iface: &str, method: &str, body: &(impl Serialize + DynamicType)) -> zbus::Result<()> {
    // An uncached proxy makes no call of its own: it only sends this one, flagged.
    let proxy = ProxyBuilder::<zbus::Proxy>::new(conn).destination(dest)?.path(path)?.interface(iface)?.cache_properties(CacheProperties::No).build().await?;
    proxy.call_noreply(method, body).await
}

/// Property `name` of `path` on `iface`.
pub async fn property<T: TryFrom<OwnedValue>>(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str) -> zbus::Result<T> {
    let value: OwnedValue = call(conn, dest, path, PROPERTIES, "Get", &(iface, name)).await?;
    T::try_from(value).map_err(|_| zbus::Error::Failure(format!("{name} has another type")))
}

/// The properties of `path` on `iface`.
pub async fn properties(conn: &Connection, dest: &str, path: &str, iface: &str) -> zbus::Result<Props> {
    call(conn, dest, path, PROPERTIES, "GetAll", &(iface,)).await
}

/// Sets property `name` of `path` on `iface`.
pub async fn set(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str, value: impl Into<Value<'_>>) -> zbus::Result<()> {
    call(conn, dest, path, PROPERTIES, "Set", &(iface, name, value.into())).await
}

/// The objects a service's ObjectManager at `path` holds.
pub async fn objects(conn: &Connection, dest: &str, path: &str) -> zbus::Result<Objects> {
    call(conn, dest, path, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &()).await
}

/// The unique name that owns `name` now.
pub async fn owner(conn: &Connection, name: &str) -> zbus::Result<String> {
    call(conn, DRIVER, DRIVER_PATH, DRIVER, "GetNameOwner", &(name,)).await
}

/// The text a service's error reply carries, when it carries one.
pub fn reason(e: &zbus::Error) -> Option<&str> {
    match e {
        zbus::Error::MethodError(_, Some(text), _) => Some(text),
        _ => None,
    }
}

// ── Values ──

/// Property `key` as a `T`, when it is there and of that type.
pub fn get<T: TryFrom<OwnedValue>>(props: &Props, key: &str) -> Option<T> {
    props.get(key).and_then(|v| v.try_clone().ok()).and_then(|v| T::try_from(v).ok())
}

/// Property `key` as text, whether it came as a string or an object path.
pub fn text(props: &Props, key: &str) -> Option<String> {
    match props.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.to_string()),
        Some(Value::ObjectPath(p)) => Some(p.to_string()),
        _ => None,
    }
}

/// A number as an integer, whatever its width and sign, for what apps send as they please.
pub fn int(value: &Value) -> Option<i64> {
    Some(match value {
        Value::U8(n) => *n as i64,
        Value::I16(n) => *n as i64,
        Value::U16(n) => *n as i64,
        Value::I32(n) => *n as i64,
        Value::U32(n) => *n as i64,
        Value::I64(n) => *n,
        Value::U64(n) => *n as i64,
        Value::F64(n) => *n as i64,
        _ => return None,
    })
}

// ── Signals ──

fn rule(narrow: impl FnOnce(Rule) -> zbus::Result<Rule>) -> zbus::Result<MatchRule<'static>> {
    narrow(MatchRule::builder().msg_type(zbus::message::Type::Signal)).map(RuleBuilder::build)
}

/// The signals `narrow` picks out, from now on; dropping the stream drops the match.
pub async fn signals(conn: &Connection, narrow: impl FnOnce(Rule) -> zbus::Result<Rule>) -> zbus::Result<MessageStream> {
    MessageStream::for_match_rule(rule(narrow)?, conn, None).await
}

/// Gives each signal `narrow` picks out to `heard`, until the handle it returns drops.
pub fn follow(conn: &Connection, narrow: impl FnOnce(Rule) -> zbus::Result<Rule>, mut heard: impl FnMut(Message) + 'static) -> Task {
    let (conn, rule) = (conn.clone(), rule(narrow));
    super::spawn(async move {
        let stream = match rule {
            Ok(rule) => MessageStream::for_match_rule(rule.clone(), &conn, None).await.map_err(|e| (rule.to_string(), e)),
            Err(e) => Err((String::new(), e)),
        };
        let mut signals = match stream {
            Ok(signals) => signals,
            Err((rule, e)) => return eprintln!("speshell: bus: could not follow {rule}: {e}"),
        };
        while let Some(Ok(msg)) = signals.next().await {
            heard(msg);
        }
    })
}

/// Narrows a rule to PropertiesChanged.
pub fn changes(r: Rule) -> zbus::Result<Rule> {
    r.interface(PROPERTIES)?.member("PropertiesChanged")
}

/// Narrows a rule to the bus's word that a name changed owner; `.arg(0, NAME)` picks the name.
pub fn owners(r: Rule) -> zbus::Result<Rule> {
    r.sender(DRIVER)?.interface(DRIVER)?.member("NameOwnerChanged")
}

/// The interface and changed properties a PropertiesChanged carries.
pub fn changed(msg: &Message) -> Option<(String, Props)> {
    msg.body().deserialize::<(String, Props, Vec<String>)>().ok().map(|(iface, props, _)| (iface, props))
}

/// Whether `msg` is a NameOwnerChanged, from whoever it claims to be.
pub fn owner_changed(msg: &Message) -> bool {
    let header = msg.header();
    header.interface().is_some_and(|i| i == DRIVER) && header.member().is_some_and(|m| m == "NameOwnerChanged")
}

/// The name and its new owner ("" when it went) a NameOwnerChanged from the bus itself says.
pub fn new_owner(msg: &Message) -> Option<(String, String)> {
    let from_bus = msg.header().sender().is_some_and(|s| s.as_str() == DRIVER);
    let (name, _, owner) = (owner_changed(msg) && from_bus).then(|| msg.body().deserialize::<(String, String, String)>().ok())??;
    Some((name, owner))
}

/// A service's unique name, followed through the bus's NameOwnerChanged. A signal that acts
/// (lock, unlock, sleep) counts only from it: any client on the bus may send one with the
/// service's path and names, even straight to this connection past the bus's match rules,
/// and zbus can't check a well-known sender itself.
pub struct Owner {
    name: &'static str,
    unique: String,
}

impl Owner {
    /// Who owns `name` now, and the bus's word of each change, to merge with the service's
    /// signals.
    pub async fn follow(conn: &Connection, name: &'static str) -> zbus::Result<(Owner, MessageStream)> {
        let changes = signals(conn, |r| owners(r)?.arg(0, name)).await?;
        let unique = owner(conn, name).await.unwrap_or_default();
        Ok((Owner { name, unique }, changes))
    }

    /// Whether `msg` counts: a signal from the owner, or the bus saying the owner changed,
    /// which this takes in (`owner_changed` tells it apart).
    pub fn heard(&mut self, msg: &Message) -> bool {
        if owner_changed(msg) {
            return match new_owner(msg) {
                Some((name, owner)) if name == self.name => {
                    self.unique = owner;
                    true
                }
                _ => false,
            };
        }
        !self.unique.is_empty() && msg.header().sender().is_some_and(|s| s.as_str() == self.unique)
    }
}
