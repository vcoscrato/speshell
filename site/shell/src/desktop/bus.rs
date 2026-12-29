//! The computer's message bus: one, for the session's services and the system's. A service here is a name with
//! objects, whose properties the bus itself reads out, changes and tells of; `Does` has the rest.
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
};

use async_channel::Sender;
use zbus::{
    Message,
    connection::{
        Builder,
        socket::{Channel, ReadHalf, Socket, WriteHalf},
    },
    export::serde::{Serialize, de::DeserializeOwned},
    message::{Flags, Type as Kind},
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value},
};

use crate::core::bus::{DRIVER, DRIVER_PATH};
pub use crate::core::bus::{Props, get};

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
/// The page's apps, as they call the shell.
const APPS: &str = ":1.99";

/// What a service does beyond keeping its properties.
pub struct Does {
    pub called: fn(Call),
    /// The shell set a property of an object: its path and name.
    pub set: fn(&str, &str),
}

struct Served {
    service: Service,
    does: Does,
    objects: BTreeMap<String, BTreeMap<&'static str, Props>>,
}

/// One of the shell's connections, and the names it took.
struct Client {
    messages: Sender<Message>,
    names: Vec<String>,
}

#[derive(Default)]
struct Bus {
    services: Vec<Served>,
    clients: Vec<Client>,
}

thread_local! {
    static BUS: RefCell<Bus> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut Bus) -> T) -> T {
    BUS.with_borrow_mut(f)
}

impl Bus {
    /// Who has a name, as the bus numbers them.
    fn owner(&self, name: &str) -> Option<String> {
        let service = self.services.iter().position(|s| s.service.name == name).map(|i| format!(":1.{}", i + 1));
        service.or_else(|| self.clients.iter().position(|c| c.names.iter().any(|n| n == name)).map(client))
    }

    fn names(&self) -> Vec<String> {
        let services = self.services.iter().map(|s| s.service.name.to_string());
        services.chain(self.clients.iter().flat_map(|c| c.names.clone())).collect()
    }

    fn served(&mut self, name: &str) -> Option<&mut Served> {
        self.services.iter_mut().enumerate().find(|(i, s)| s.service.name == name || format!(":1.{}", i + 1) == name).map(|(_, s)| s)
    }

    fn tell(&self, message: zbus::Result<Message>) {
        match message {
            Ok(message) => self.clients.iter().for_each(|c| _ = c.messages.try_send(message.clone())),
            Err(e) => eprintln!("The page's bus: {e}"),
        }
    }
}

fn client(n: usize) -> String {
    format!(":1.{}", 100 + n)
}

/// A connection of the shell's to the bus.
pub fn connect() -> zbus::Result<Builder<'static>> {
    let (here, there) = Channel::pair();
    let (mut read, mut write) = there.split().take();
    let (messages, outgoing) = async_channel::unbounded();
    let from = with(|b| {
        b.clients.push(Client { messages, names: Vec::new() });
        b.clients.len() - 1
    });
    let _ = slint::spawn_local(async move {
        while let Ok(message) = outgoing.recv().await {
            if write.send_message(&message).await.is_err() {
                break;
            }
        }
    });
    let _ = slint::spawn_local(async move {
        while let Ok(message) = read.receive_message(0, &mut Vec::new()).await {
            if message.message_type() == Kind::MethodCall {
                called(from, message);
            }
        }
    });
    Builder::authenticated_socket(here, "0123456789abcdef0123456789abcdef")
}

/// A method the shell called, to answer now or later.
pub struct Call {
    message: Message,
    client: usize,
    /// Who was called.
    to: String,
}

impl Call {
    pub fn path(&self) -> String {
        self.message.header().path().map(|p| p.to_string()).unwrap_or_default()
    }
    fn iface(&self) -> String {
        self.message.header().interface().map(|i| i.to_string()).unwrap_or_default()
    }
    pub fn method(&self) -> String {
        self.message.header().member().map(|m| m.to_string()).unwrap_or_default()
    }
    pub fn args<T: DeserializeOwned + Type>(&self) -> Option<T> {
        self.message.body().deserialize().map_err(|e| eprintln!("{}.{}: {e}", self.iface(), self.method())).ok()
    }

    fn answer(&self, reply: zbus::Result<Message>) {
        if self.message.primary_header().flags().contains(Flags::NoReplyExpected) {
            return;
        }
        match reply {
            Ok(reply) => with(|b| _ = b.clients[self.client].messages.try_send(reply)),
            Err(e) => eprintln!("{}.{}: {e}", self.iface(), self.method()),
        }
    }

    pub fn reply(&self, body: &(impl Serialize + DynamicType)) {
        self.answer((|| Message::method_return(&self.message.header())?.sender(self.to.as_str())?.build(body))());
    }

    pub fn refuse(&self, error: &str, why: &str) {
        self.answer((|| Message::error(&self.message.header(), error)?.sender(self.to.as_str())?.build(&(why,)))());
    }

    /// For what nothing here answers to: the shell's side has then outgrown the page's.
    pub fn unknown(&self) {
        let what = format!("{} has no {}.{} on this page", self.to, self.iface(), self.method());
        eprintln!("{what}");
        self.refuse("org.freedesktop.DBus.Error.UnknownMethod", &what);
    }
}

fn called(client: usize, message: Message) {
    let to = message.header().destination().map(|d| d.to_string()).unwrap_or_default();
    let mut call = Call { message, client, to };
    if call.to == DRIVER {
        return driver(call);
    }
    let Some((service, does)) = with(|b| b.served(&call.to).map(|s| (s.service, s.does.called))) else {
        return call.refuse("org.freedesktop.DBus.Error.ServiceUnknown", "Nothing here has that name.");
    };
    call.to = service.owner();
    match call.iface().as_str() {
        PROPERTIES => properties(service, call),
        OBJECT_MANAGER => call.reply(&service.objects()),
        _ => does(call),
    }
}

fn driver(call: Call) {
    let name = |call: &Call| call.message.body().deserialize::<String>().unwrap_or_default();
    match call.method().as_str() {
        "Hello" => call.reply(&client(call.client)),
        "AddMatch" | "RemoveMatch" => call.reply(&()),
        "ListNames" => call.reply(&with(|b| b.names())),
        "NameHasOwner" => call.reply(&with(|b| b.owner(&name(&call))).is_some()),
        "GetNameOwner" => match with(|b| b.owner(&name(&call))) {
            Some(owner) => call.reply(&owner),
            None => call.refuse("org.freedesktop.DBus.Error.NameHasNoOwner", "Nobody has that name."),
        },
        "GetConnectionUnixProcessID" => call.refuse("org.freedesktop.DBus.Error.UnixProcessIdUnknown", "There are no processes here."),
        "RequestName" => {
            let Some((name, _)) = call.args::<(String, u32)>() else { return call.unknown() };
            with(|b| b.clients[call.client].names.push(name));
            // It is the owner now.
            call.reply(&1u32);
        }
        _ => call.unknown(),
    }
}

fn properties(service: Service, call: Call) {
    let path = call.path();
    match call.method().as_str() {
        "GetAll" => {
            let iface: String = call.args().unwrap_or_default();
            match service.props(&path, &iface) {
                Some(props) => call.reply(&props),
                None => call.refuse("org.freedesktop.DBus.Error.UnknownObject", "There is no such object."),
            }
        }
        "Get" => {
            let (iface, name): (String, String) = call.args().unwrap_or_default();
            match service.props(&path, &iface).and_then(|mut props| props.remove(&name)) {
                Some(value) => call.reply(&Value::from(value)),
                None => call.refuse("org.freedesktop.DBus.Error.UnknownProperty", "There is no such property."),
            }
        }
        "Set" => {
            let Some((iface, name, value)) = call.args::<(String, String, OwnedValue)>() else { return call.unknown() };
            service.set(&path, &iface, &name, value);
            if let Some(set) = with(|b| b.served(service.name).map(|s| s.does.set)) {
                set(&path, &name);
            }
            call.reply(&());
        }
        _ => call.unknown(),
    }
}

pub fn props<const N: usize>(list: [(&str, Value<'static>); N]) -> Props {
    list.into_iter().map(|(name, value)| (name.into(), value.try_into().expect("a value"))).collect()
}

pub fn path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path).expect("a path")
}

pub fn paths<'a>(list: impl IntoIterator<Item = &'a String>) -> Vec<OwnedObjectPath> {
    list.into_iter().map(|p| path(p)).collect()
}

/// Whether anyone has a name.
pub fn has(name: &str) -> bool {
    with(|b| b.owner(name)).is_some()
}

/// Calls a method of the shell, as an app does.
pub fn call(name: &str, path: &'static str, method: &'static str, body: &(impl Serialize + DynamicType)) {
    call_from(APPS, name, path, method, body);
}

fn call_from(from: &str, name: &str, path: &'static str, method: &'static str, body: &(impl Serialize + DynamicType)) {
    let message = || Message::method_call(path, method)?.interface(name)?.destination(name)?.sender(from)?.build(body);
    with(|b| {
        if let Some(client) = b.clients.iter().find(|c| c.names.iter().any(|n| n == name))
            && let Ok(message) = message()
        {
            let _ = client.messages.try_send(message);
        }
    });
}

#[derive(Clone, Copy)]
pub struct Service {
    pub name: &'static str,
    /// Where its ObjectManager is; empty for one without.
    pub manager: &'static str,
}

impl Service {
    pub fn start(self, does: Does) {
        with(|b| b.services.push(Served { service: self, does, objects: BTreeMap::new() }));
    }

    fn owner(self) -> String {
        with(|b| b.owner(self.name)).unwrap_or_default()
    }

    /// Calls a method of the shell, which then knows who asked.
    pub fn call(self, name: &str, path: &'static str, method: &'static str, body: &(impl Serialize + DynamicType)) {
        call_from(&self.owner(), name, path, method, body);
    }

    pub fn signal(self, path: &str, iface: &str, name: &str, body: &(impl Serialize + DynamicType)) {
        let from = self.owner();
        with(|b| b.tell((|| Message::signal(path, iface, name)?.sender(from.as_str())?.build(body))()));
    }

    pub fn add(self, at: &str, iface: &'static str, props: Props) {
        if !self.manager.is_empty() {
            self.signal(self.manager, OBJECT_MANAGER, "InterfacesAdded", &(path(at), HashMap::from([(iface, &props)])));
        }
        with(|b| b.served(self.name).map(|s| s.objects.entry(at.into()).or_default().insert(iface, props)));
    }

    pub fn remove(self, at: &str, iface: &str) {
        with(|b| {
            if let Some(s) = b.served(self.name) {
                s.objects.get_mut(at).map(|ifaces| ifaces.remove(iface));
                s.objects.retain(|_, ifaces| !ifaces.is_empty());
            }
        });
        if !self.manager.is_empty() {
            self.signal(self.manager, OBJECT_MANAGER, "InterfacesRemoved", &(path(at), vec![iface]));
        }
    }

    /// Its objects with an interface.
    pub fn each(self, iface: &str) -> Vec<String> {
        with(|b| b.served(self.name).map(|s| s.objects.iter().filter(|(_, ifaces)| ifaces.contains_key(iface)).map(|(path, _)| path.clone()).collect()))
            .unwrap_or_default()
    }

    fn objects(self) -> HashMap<OwnedObjectPath, HashMap<&'static str, Props>> {
        let all: Vec<(String, Vec<&'static str>)> =
            with(|b| b.served(self.name).map(|s| s.objects.iter().map(|(path, ifaces)| (path.clone(), ifaces.keys().copied().collect())).collect()))
                .unwrap_or_default();
        all.into_iter().map(|(at, ifaces)| (path(&at), ifaces.into_iter().filter_map(|i| Some((i, self.props(&at, i)?))).collect())).collect()
    }

    pub fn props(self, path: &str, iface: &str) -> Option<Props> {
        with(|b| {
            let props = b.served(self.name)?.objects.get(path)?.get(iface)?;
            Some(props.iter().filter_map(|(name, value)| Some((name.clone(), value.try_clone().ok()?))).collect())
        })
    }

    pub fn get<T: TryFrom<OwnedValue>>(self, path: &str, iface: &str, name: &str) -> Option<T> {
        get(&self.props(path, iface)?, name)
    }

    /// Changes a property without a word.
    pub fn keep(self, path: &str, iface: &str, name: &str, value: impl Into<Value<'static>>) -> bool {
        let Ok(value) = OwnedValue::try_from(value.into()) else { return false };
        let kept = with(|b| {
            let props = b.served(self.name)?.objects.get_mut(path)?.get_mut(iface)?;
            (props.get(name) != Some(&value)).then(|| props.insert(name.into(), value))
        });
        kept.is_some()
    }

    pub fn set(self, path: &str, iface: &str, name: &str, value: impl Into<Value<'static>>) {
        if self.keep(path, iface, name, value)
            && let Some(value) = self.props(path, iface).and_then(|mut props| props.remove(name))
        {
            self.signal(path, PROPERTIES, "PropertiesChanged", &(iface, HashMap::from([(name, value)]), Vec::<String>::new()));
        }
    }
}
