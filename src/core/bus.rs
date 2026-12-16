//! Shared D-Bus connections, helpers, signal subscriptions, and owner verification.

use std::{
    cell::RefCell,
    collections::HashMap,
    pin::Pin,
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

pub const DRIVER: &str = "org.freedesktop.DBus";
pub const DRIVER_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub type Props = HashMap<String, OwnedValue>;
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;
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

pub async fn session() -> zbus::Result<Connection> {
    shared(&SESSION, Builder::session).await
}

/// Serve a desktop name when it becomes free without replacing an existing owner.
pub async fn queue_name(conn: &Connection, name: &'static str) -> zbus::Result<zbus::fdo::RequestNameReply> {
    // zbus defaults include ReplaceExisting and DoNotQueue.
    conn.request_name_with_flags(name, enumflags2::BitFlags::empty()).await
}

pub fn system_enabled() -> bool {
    std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").is_none_or(|address| address != "unix:path=/dev/null")
}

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
        // Detached on the loop so cancelling the first caller never wedges State::Connecting.
        let _ = slint::spawn_local(async move {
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
        });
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

pub async fn tell(conn: &Connection, dest: &str, path: &str, iface: &str, method: &str, body: &(impl Serialize + DynamicType)) -> zbus::Result<()> {
    let proxy = ProxyBuilder::<zbus::Proxy>::new(conn).destination(dest)?.path(path)?.interface(iface)?.cache_properties(CacheProperties::No).build().await?;
    proxy.call_noreply(method, body).await
}

pub async fn property<T: TryFrom<OwnedValue>>(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str) -> zbus::Result<T> {
    let value: OwnedValue = call(conn, dest, path, PROPERTIES, "Get", &(iface, name)).await?;
    T::try_from(value).map_err(|_| zbus::Error::Failure(format!("{name} has another type")))
}

pub async fn properties(conn: &Connection, dest: &str, path: &str, iface: &str) -> zbus::Result<Props> {
    call(conn, dest, path, PROPERTIES, "GetAll", &(iface,)).await
}

pub async fn set(conn: &Connection, dest: &str, path: &str, iface: &str, name: &str, value: impl Into<Value<'_>>) -> zbus::Result<()> {
    call(conn, dest, path, PROPERTIES, "Set", &(iface, name, value.into())).await
}

pub async fn objects(conn: &Connection, dest: &str, path: &str) -> zbus::Result<Objects> {
    call(conn, dest, path, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &()).await
}

pub async fn owner(conn: &Connection, name: &str) -> zbus::Result<String> {
    call(conn, DRIVER, DRIVER_PATH, DRIVER, "GetNameOwner", &(name,)).await
}

pub fn reason(e: &zbus::Error) -> Option<&str> {
    match e {
        zbus::Error::MethodError(_, Some(text), _) => Some(text),
        _ => None,
    }
}

// ── Values ──

pub fn get<T: TryFrom<OwnedValue>>(props: &Props, key: &str) -> Option<T> {
    props.get(key).and_then(|v| v.try_clone().ok()).and_then(|v| T::try_from(v).ok())
}

pub fn text(props: &Props, key: &str) -> Option<String> {
    match props.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.to_string()),
        Some(Value::ObjectPath(p)) => Some(p.to_string()),
        _ => None,
    }
}

pub fn int(value: &Value) -> Option<i64> {
    Some(match *value {
        Value::U8(n) => n as i64,
        Value::I16(n) => n as i64,
        Value::U16(n) => n as i64,
        Value::I32(n) => n as i64,
        Value::U32(n) => n as i64,
        Value::I64(n) => n,
        Value::U64(n) => n as i64,
        Value::F64(n) => n as i64,
        _ => return None,
    })
}

// ── Signals ──

fn rule(narrow: impl FnOnce(Rule) -> zbus::Result<Rule>) -> zbus::Result<MatchRule<'static>> {
    narrow(MatchRule::builder().msg_type(zbus::message::Type::Signal)).map(RuleBuilder::build)
}

pub async fn signals(conn: &Connection, narrow: impl FnOnce(Rule) -> zbus::Result<Rule>) -> zbus::Result<MessageStream> {
    MessageStream::for_match_rule(rule(narrow)?, conn, None).await
}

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

pub fn changes(r: Rule) -> zbus::Result<Rule> {
    r.interface(PROPERTIES)?.member("PropertiesChanged")
}

pub fn owners(r: Rule) -> zbus::Result<Rule> {
    r.sender(DRIVER)?.interface(DRIVER)?.member("NameOwnerChanged")
}

pub fn changed(msg: &Message) -> Option<(String, Props)> {
    msg.body().deserialize::<(String, Props, Vec<String>)>().ok().map(|(iface, props, _)| (iface, props))
}

pub fn owner_changed(msg: &Message) -> bool {
    let header = msg.header();
    header.interface().is_some_and(|i| i == DRIVER) && header.member().is_some_and(|m| m == "NameOwnerChanged")
}

fn owner_triple(msg: &Message) -> Option<(String, String, String)> {
    let from_bus = msg.header().sender().is_some_and(|s| s.as_str() == DRIVER);
    (owner_changed(msg) && from_bus).then(|| msg.body().deserialize::<(String, String, String)>().ok())?
}

pub fn new_owner(msg: &Message) -> Option<(String, String)> {
    owner_triple(msg).map(|(name, _, owner)| (name, owner))
}

/// Tracks a well-known name's unique bus owner so forged signals cannot spoof system services.
pub struct Owner {
    name: &'static str,
    unique: String,
}

impl Owner {
    pub async fn follow(conn: &Connection, name: &'static str) -> zbus::Result<(Owner, MessageStream)> {
        let changes = signals(conn, |r| owners(r)?.arg(0, name)).await?;
        let unique = owner(conn, name).await.unwrap_or_default();
        Ok((Owner { name, unique }, changes))
    }

    pub fn heard(&mut self, msg: &Message) -> bool {
        if !owner_changed(msg) {
            return !self.unique.is_empty() && msg.header().sender().is_some_and(|s| s.as_str() == self.unique);
        }
        let Some((name, old, new)) = owner_triple(msg) else { return false };
        // Ignore a stale exit from an owner already superseded before GetNameOwner.
        if name != self.name || (new.is_empty() && !self.unique.is_empty() && old != self.unique) {
            return false;
        }
        self.unique = new;
        true
    }
}

/// Polls `owner` changes strictly ahead of service `streams`, preventing a signal from a newly
/// acquired owner from being processed before `NameOwnerChanged`.
pub async fn next_owned(owner: &mut MessageStream, streams: &mut [MessageStream]) -> Option<Message> {
    futures_lite::future::poll_fn(|cx| {
        for s in std::iter::once(&mut *owner).chain(streams.iter_mut()) {
            if let Poll::Ready(item) = Pin::new(s).poll_next(cx) {
                return match item {
                    Some(Ok(msg)) => Poll::Ready(Some(msg)),
                    Some(Err(_)) => {
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                    None => Poll::Ready(None),
                };
            }
        }
        Poll::Pending
    })
    .await
}
