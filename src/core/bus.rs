//! Shared D-Bus connections, calls and signals, and the mirror of a system service that its
//! feature reads.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, VecDeque},
    future::poll_fn,
    pin::Pin,
    rc::Rc,
    task::{Poll, Waker},
    thread::LocalKey,
    time::Duration,
};

use futures_lite::StreamExt;
use zbus::{
    Connection, MatchRule, Message, MessageStream,
    connection::Builder,
    export::serde::{Serialize, de::DeserializeOwned},
    match_rule::Builder as RuleBuilder,
    message::Flags,
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value},
};

use super::{Task, all, within};

pub const DRIVER: &str = "org.freedesktop.DBus";
pub const DRIVER_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

pub type Props = HashMap<String, OwnedValue>;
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
    poll_fn(|cx| {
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

/// Calls a method without waiting for, or asking for, a reply.
pub async fn tell(conn: &Connection, dest: &str, path: &str, iface: &str, method: &str, body: &(impl Serialize + DynamicType)) -> zbus::Result<()> {
    let msg = Message::method_call(path, method)?.destination(dest)?.interface(iface)?.with_flags(Flags::NoReplyExpected)?.build(body)?;
    conn.send(&msg).await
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

pub async fn owner(conn: &Connection, name: &str) -> zbus::Result<String> {
    call(conn, DRIVER, DRIVER_PATH, DRIVER, "GetNameOwner", &(name,)).await
}

/// The process behind a name.
pub async fn pid(conn: &Connection, name: &str) -> zbus::Result<u32> {
    call(conn, DRIVER, DRIVER_PATH, DRIVER, "GetConnectionUnixProcessID", &(name,)).await
}

/// Whether a call failed because no one has the name it went to.
pub fn no_one(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, ..) if matches!(name.as_str(), "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner"))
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

pub fn changes(r: Rule) -> zbus::Result<Rule> {
    r.interface(PROPERTIES)?.member("PropertiesChanged")
}

pub fn owners(r: Rule) -> zbus::Result<Rule> {
    r.sender(DRIVER)?.interface(DRIVER)?.member("NameOwnerChanged")
}

pub fn changed(msg: &Message) -> Option<(String, Props)> {
    msg.body().deserialize::<(String, Props, Vec<String>)>().ok().map(|(iface, props, _)| (iface, props))
}

fn owner_changed(msg: &Message) -> bool {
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

    /// Whether the name has an owner.
    pub fn present(&self) -> bool {
        !self.unique.is_empty()
    }
}

/// Polls `owner` changes strictly ahead of service `streams`, preventing a signal from a newly
/// acquired owner from being processed before `NameOwnerChanged`. Unreadable messages are
/// skipped.
pub async fn next_owned(owner: &mut MessageStream, streams: &mut [MessageStream]) -> Option<Message> {
    poll_fn(|cx| {
        for s in std::iter::once(&mut *owner).chain(streams.iter_mut()) {
            loop {
                match Pin::new(&mut *s).poll_next(cx) {
                    Poll::Ready(Some(Ok(msg))) => return Poll::Ready(Some(msg)),
                    Poll::Ready(Some(Err(_))) => {}
                    Poll::Ready(None) => return Poll::Ready(None),
                    Poll::Pending => break,
                }
            }
        }
        Poll::Pending
    })
    .await
}

// ── Mirrors ──

/// How long a service that left may take to come back before its objects go: a restart shows no gap.
const RESTART: Duration = Duration::from_secs(2);

type Object = Rc<Props>;
/// Interface → path → properties.
type Objects = HashMap<&'static str, BTreeMap<String, Object>>;

/// What to follow of a service.
#[derive(Clone)]
pub enum Part {
    /// One object's interface: its path, the interface.
    Object(String, &'static str),
    /// Every object under a path that has an interface, through the service's ObjectManager.
    Under(&'static str, &'static str),
    /// The objects that a mirrored interface's property lists, with their interface as it was when
    /// they came: the listing interface, its property, the objects' interface.
    Listed(&'static str, &'static str, &'static str),
    /// The changes to an interface of the `Listed` objects.
    Changes(&'static str),
    /// A signal of the objects at and under a path: the path, the interface, the signal.
    Signal(&'static str, &'static str, &'static str),
}

impl Part {
    fn holds(&self, iface: &str, path: &str) -> bool {
        match self {
            Part::Object(at, i) => *i == iface && at == path,
            Part::Under(dir, i) => *i == iface && path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')),
            Part::Listed(_, _, i) => *i == iface,
            Part::Changes(_) | Part::Signal(..) => false,
        }
    }

    fn rule(&self, r: Rule) -> zbus::Result<Rule> {
        match self {
            Part::Object(path, iface) => changes(r)?.path(path.clone())?.arg(0, *iface),
            Part::Under(dir, iface) => changes(r)?.path_namespace(*dir)?.arg(0, *iface),
            Part::Changes(iface) => changes(r)?.arg(0, *iface),
            Part::Signal(dir, iface, member) => r.path_namespace(*dir)?.interface(*iface)?.member(*member),
            Part::Listed(..) => unreachable!("the property that lists the objects tells"),
        }
    }
}

/// What a follower hears.
pub enum News<'a> {
    /// All of it was read, or is gone with the service: at the start, and when the service restarts.
    Loaded,
    /// Properties or objects changed, once for all that came together.
    Changed,
    Signal(&'a Message),
}

/// A copy of the objects of a system service that are being followed, kept current by its signals.
/// Only signals from the connection that owns the service's name count: the bus checks a
/// broadcast's sender, but not that of a signal another client sends straight to Speshell.
#[derive(Clone)]
pub struct Mirror(Rc<Inner>);

struct Inner {
    service: &'static str,
    /// The path of its ObjectManager, for `Part::Under`.
    manager: &'static str,
    objects: RefCell<Objects>,
    follows: RefCell<Vec<Rc<[Part]>>>,
    waiting: RefCell<Vec<Waker>>,
}

/// Follows parts of a service until it drops; what no one else follows then leaves the mirror.
pub struct Follow {
    mirror: Mirror,
    parts: Rc<[Part]>,
    _task: Task,
}

impl Drop for Follow {
    fn drop(&mut self) {
        let mut follows = self.mirror.0.follows.borrow_mut();
        follows.retain(|parts| !Rc::ptr_eq(parts, &self.parts));
        self.mirror.clear(&self.parts, |iface, path| follows.iter().flat_map(|parts| parts.iter()).any(|p| p.holds(iface, path)));
    }
}

impl Mirror {
    pub fn new(service: &'static str, manager: &'static str) -> Mirror {
        Mirror(Rc::new(Inner { service, manager, objects: RefCell::default(), follows: RefCell::default(), waiting: RefCell::default() }))
    }

    /// The objects with an interface, by path.
    pub fn each(&self, iface: &str) -> Vec<(String, Object)> {
        self.0.objects.borrow().get(iface).map(|objects| objects.iter().map(|(path, props)| (path.clone(), props.clone())).collect()).unwrap_or_default()
    }

    /// An object's properties; none when it isn't there.
    pub fn props(&self, path: &str, iface: &str) -> Object {
        self.0.objects.borrow().get(iface).and_then(|objects| objects.get(path)).cloned().unwrap_or_default()
    }

    pub fn get<T: TryFrom<OwnedValue>>(&self, path: &str, iface: &str, name: &str) -> Option<T> {
        get(&self.props(path, iface), name)
    }

    /// Waits until `done` holds, looking again after each change.
    pub async fn until(&self, done: impl Fn() -> bool) {
        poll_fn(|cx| {
            if done() {
                return Poll::Ready(());
            }
            self.0.waiting.borrow_mut().push(cx.waker().clone());
            Poll::Pending
        })
        .await;
    }

    pub async fn call<R: DeserializeOwned + Type>(&self, path: &str, iface: &str, method: &str, body: &(impl Serialize + DynamicType)) -> zbus::Result<R> {
        call(&system().await?, self.0.service, path, iface, method, body).await
    }

    pub async fn set(&self, path: &str, iface: &str, name: &str, value: impl Into<Value<'_>>) -> zbus::Result<()> {
        set(&system().await?, self.0.service, path, iface, name, value).await
    }

    /// Calls a method whose outcome only shows in what the service then tells.
    pub fn tell(&self, path: &str, iface: &'static str, method: &'static str, body: impl Serialize + DynamicType + 'static) {
        let (service, path) = (self.0.service, path.to_string());
        let _ = slint::spawn_local(async move {
            if let Ok(conn) = system().await {
                let _ = tell(&conn, service, &path, iface, method, &body).await;
            }
        });
    }

    /// Sets a property, as `tell` calls a method.
    pub fn put(&self, path: &str, iface: &'static str, name: &'static str, value: impl Into<Value<'static>>) {
        self.tell(path, PROPERTIES, "Set", (iface, name, value.into()));
    }

    /// Reads `parts` and follows them until what it returns drops.
    pub fn follow(&self, parts: Vec<Part>, heard: impl Fn(News) + 'static) -> Follow {
        let parts: Rc<[Part]> = parts.into();
        self.0.follows.borrow_mut().push(parts.clone());
        let (mirror, followed) = (self.clone(), parts.clone());
        let task = super::spawn(async move {
            if let Err(e) = mirror.run(&followed, &heard).await {
                if system_enabled() {
                    eprintln!("speshell: could not follow {}: {e}", mirror.0.service);
                }
                heard(News::Loaded);
            }
        });
        Follow { mirror: self.clone(), parts, _task: task }
    }

    async fn run(&self, parts: &[Part], heard: &impl Fn(News)) -> zbus::Result<()> {
        let conn = system().await?;
        let mut rules = Vec::new();
        for part in parts.iter().filter(|part| !matches!(part, Part::Listed(..))) {
            rules.push(rule(|r| part.rule(r.sender(self.0.service)?))?);
        }
        if parts.iter().any(|part| matches!(part, Part::Under(..))) {
            rules.push(rule(|r| r.sender(self.0.service)?.path(self.0.manager)?.interface(OBJECT_MANAGER))?);
        }
        // Subscribed before the first reading, so that no change is missed.
        let streams = all(rules.into_iter().map(|rule| MessageStream::for_match_rule(rule, &conn, None))).await.into_iter().collect::<zbus::Result<_>>()?;
        let (mut owner, owners) = Owner::follow(&conn, self.0.service).await?;
        let mut inbox = Inbox { owners, streams, held: VecDeque::new() };
        inbox.during(self.load(&conn, parts)).await;
        self.tell_all(heard, News::Loaded);
        let mut changed = false;
        loop {
            let ready = futures_lite::future::poll_once(inbox.next()).await;
            if ready.is_none() && std::mem::take(&mut changed) {
                self.tell_all(heard, News::Changed);
            }
            let next = match ready {
                Some(next) => next,
                None => inbox.next().await,
            };
            let Some(msg) = next else { return Ok(()) };
            if !owner.heard(&msg) {
                continue;
            }
            if owner_changed(&msg) {
                while !owner.present()
                    && let Some(Some(Ok(msg))) = within(RESTART, inbox.owners.next()).await
                {
                    owner.heard(&msg);
                }
                if owner.present() {
                    inbox.during(self.load(&conn, parts)).await;
                } else {
                    self.clear(parts, |_, _| false);
                }
                self.tell_all(heard, News::Loaded);
            } else if msg.header().interface().is_some_and(|i| i == PROPERTIES || i == OBJECT_MANAGER) {
                inbox.during(self.apply(&conn, parts, &msg)).await;
                changed = true;
            } else {
                heard(News::Signal(&msg));
            }
        }
    }

    fn tell_all(&self, heard: &impl Fn(News), news: News) {
        self.0.waiting.take().into_iter().for_each(Waker::wake);
        heard(news);
    }

    /// Lets go of what `parts` hold, but for what `keep` picks.
    fn clear(&self, parts: &[Part], keep: impl Fn(&str, &str) -> bool) {
        for (iface, objects) in self.0.objects.borrow_mut().iter_mut() {
            objects.retain(|path, _| !parts.iter().any(|part| part.holds(iface, path)) || keep(iface, path));
        }
    }

    /// Reads all of `parts`, then replaces what the mirror held of them.
    async fn load(&self, conn: &Connection, parts: &[Part]) {
        type Managed = HashMap<OwnedObjectPath, HashMap<String, Props>>;
        let service = self.0.service;
        let fresh = RefCell::new(Objects::new());
        if parts.iter().any(|part| matches!(part, Part::Under(..))) {
            let managed: Managed = call(conn, service, self.0.manager, OBJECT_MANAGER, "GetManagedObjects", &()).await.unwrap_or_default();
            for (path, ifaces) in managed {
                add(&mut fresh.borrow_mut(), parts, &path, ifaces);
            }
        }
        let single = parts.iter().filter_map(|part| if let Part::Object(path, iface) = part { Some((path, *iface)) } else { None });
        for (path, iface, props) in all(single.map(|(path, iface)| async move { (path, iface, properties(conn, service, path, iface).await) })).await {
            if let Ok(props) = props {
                fresh.borrow_mut().entry(iface).or_default().insert(path.clone(), props.into());
            }
        }
        self.read_listed(conn, parts, &fresh).await;
        self.clear(parts, |_, _| false);
        let mut objects = self.0.objects.borrow_mut();
        for (iface, fresh) in fresh.take() {
            objects.entry(iface).or_default().extend(fresh);
        }
    }

    /// Reads the objects that came onto a `Part::Listed` property, and lets go of those that left it.
    async fn read_listed(&self, conn: &Connection, parts: &[Part], objects: &RefCell<Objects>) {
        for part in parts {
            let Part::Listed(by, name, iface) = part else { continue };
            let new = {
                let mut objects = objects.borrow_mut();
                let listing = objects.get(by).into_iter().flat_map(BTreeMap::values);
                let listed: Vec<String> = listing.filter_map(|props| get::<Vec<OwnedObjectPath>>(props, name)).flatten().map(|p| p.to_string()).collect();
                let held = objects.entry(iface).or_default();
                held.retain(|path, _| listed.contains(path));
                listed.into_iter().filter(|path| !held.contains_key(path)).collect::<Vec<_>>()
            };
            for (props, path) in all(new.into_iter().map(|path| async { (properties(conn, self.0.service, &path, iface).await, path) })).await {
                if let Ok(props) = props {
                    objects.borrow_mut().entry(iface).or_default().insert(path, props.into());
                }
            }
        }
    }

    /// Takes in a change of properties, or objects that came or left.
    async fn apply(&self, conn: &Connection, parts: &[Part], msg: &Message) {
        let body = msg.body();
        if let (Some(path), Ok((iface, props, invalidated))) = (msg.header().path(), body.deserialize::<(String, Props, Vec<String>)>()) {
            // One that the service did not tell of before: its first change tells to read it.
            let late = parts.iter().find_map(|part| match part {
                Part::Object(_, i) | Part::Under(_, i) if part.holds(&iface, path) && self.props(path, i).is_empty() => Some(*i),
                _ => None,
            });
            let whole = if late.is_some() || !invalidated.is_empty() { properties(conn, self.0.service, path, &iface).await.ok() } else { None };
            let mut objects = self.0.objects.borrow_mut();
            if let (Some(iface), Some(whole)) = (late, &whole) {
                objects.entry(iface).or_default().insert(path.to_string(), whole.clone().into());
            } else if let Some(held) = objects.get_mut(iface.as_str()).and_then(|objects| objects.get_mut(path.as_str())) {
                Rc::make_mut(held).extend(whole.unwrap_or(props));
            }
        } else if let Ok((path, ifaces)) = body.deserialize::<(OwnedObjectPath, HashMap<String, Props>)>() {
            add(&mut self.0.objects.borrow_mut(), parts, &path, ifaces);
        } else if let Ok((path, ifaces)) = body.deserialize::<(OwnedObjectPath, Vec<String>)>() {
            for iface in ifaces {
                if let Some(objects) = self.0.objects.borrow_mut().get_mut(iface.as_str()) {
                    objects.remove(path.as_str());
                }
            }
        }
        self.read_listed(conn, parts, &self.0.objects).await;
    }
}

/// Adds the interfaces of an object the ObjectManager told of that `parts` hold.
fn add(objects: &mut Objects, parts: &[Part], path: &str, mut ifaces: HashMap<String, Props>) {
    for part in parts {
        if let Part::Under(_, iface) = part
            && part.holds(iface, path)
            && let Some(props) = ifaces.remove(*iface)
        {
            objects.entry(iface).or_default().insert(path.into(), props.into());
        }
    }
}

/// A follower's signals.
struct Inbox {
    owners: MessageStream,
    streams: Vec<MessageStream>,
    held: VecDeque<Message>,
}

impl Inbox {
    async fn next(&mut self) -> Option<Message> {
        match self.held.pop_front() {
            Some(msg) => Some(msg),
            None => next_owned(&mut self.owners, &mut self.streams).await,
        }
    }

    /// Awaits `calls` while setting aside the signals that come: a stream left to fill up stops the
    /// whole connection, and the answers with it.
    async fn during(&mut self, calls: impl Future<Output = ()>) {
        let Inbox { owners, streams, held } = self;
        let hold = async {
            while let Some(msg) = next_owned(owners, streams).await {
                held.push_back(msg);
            }
            std::future::pending::<()>().await;
        };
        futures_lite::future::or(calls, hold).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner_change(sender: &str, name: &str, old: &str, new: &str) -> Message {
        Message::signal(DRIVER_PATH, DRIVER, "NameOwnerChanged").unwrap().sender(sender).unwrap().build(&(name, old, new)).unwrap()
    }

    fn signal(sender: &str) -> Message {
        Message::signal("/org/example", "org.example.Service", "Changed").unwrap().sender(sender).unwrap().build(&()).unwrap()
    }

    #[test]
    fn owner_trusts_only_the_current_owner_and_the_bus() {
        let mut owner = Owner { name: "org.example.Service", unique: String::new() };
        assert!(!owner.present() && !owner.heard(&signal(":1.7")));
        assert!(!owner.heard(&owner_change(":1.9", "org.example.Service", "", ":1.9")), "forged by a peer");
        assert!(!owner.heard(&owner_change(DRIVER, "org.example.Other", "", ":1.9")), "another name");
        assert!(owner.heard(&owner_change(DRIVER, "org.example.Service", "", ":1.7")));
        assert!(owner.present() && owner.heard(&signal(":1.7")) && !owner.heard(&signal(":1.8")));
        assert!(!owner.heard(&owner_change(DRIVER, "org.example.Service", ":1.3", "")), "a stale exit");
        assert!(owner.heard(&owner_change(DRIVER, "org.example.Service", ":1.7", "")));
        assert!(!owner.present() && !owner.heard(&signal(":1.7")));
    }
}
