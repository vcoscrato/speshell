//! Following PipeWire's graph: a client of its native protocol that only reads the registry,
//! the objects that exist and the properties the server shows every client.

use std::{cell::Cell, collections::HashMap, io, os::unix::net::UnixStream, path::PathBuf, rc::Rc, time::Duration};

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};

use super::watch;

/// An object in the graph: its interface, as "Node" or "Link", and its public properties.
pub struct Global {
    pub kind: String,
    pub props: HashMap<String, String>,
}

impl Global {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.props.get(key).map(String::as_str)
    }

    /// The object a property names by id, as a link's "link.input.node".
    pub fn id(&self, key: &str) -> Option<u32> {
        self.get(key)?.parse().ok()
    }
}

pub type Graph = HashMap<u32, Global>;

// Object ids and opcodes from pipewire/core.h and client.h; POD types from spa/utils/type.h.
const CORE: u32 = 0;
const CLIENT: u32 = 1;
const REGISTRY: u32 = 2;
const HELLO: u32 = 1;
const PING: u32 = 2;
const PONG: u32 = 3;
const GET_REGISTRY: u32 = 5;
const UPDATE_PROPERTIES: u32 = 2;
const GLOBAL: u32 = 0;
const GLOBAL_REMOVE: u32 = 1;
const NONE: u32 = 1;
const ID: u32 = 3;
const INT: u32 = 4;
const STRING: u32 = 8;
const STRUCT: u32 = 14;

/// Appends a POD: its body's size and type, the body, and padding to eight bytes.
fn pod(out: &mut Vec<u8>, kind: u32, body: &[u8]) {
    out.extend((body.len() as u32).to_ne_bytes());
    out.extend(kind.to_ne_bytes());
    out.extend(body);
    out.resize(out.len().next_multiple_of(8), 0);
}

fn int(out: &mut Vec<u8>, value: u32) {
    pod(out, INT, &value.to_ne_bytes());
}

fn string(out: &mut Vec<u8>, value: &str) {
    pod(out, STRING, &[value.as_bytes(), &[0]].concat());
}

fn members(out: &mut Vec<u8>, write: impl FnOnce(&mut Vec<u8>)) {
    let mut body = Vec::new();
    write(&mut body);
    pod(out, STRUCT, &body);
}

/// Appends a message to object `id`: a header with the opcode and size, then the arguments.
fn message(out: &mut Vec<u8>, id: u32, opcode: u32, args: impl FnOnce(&mut Vec<u8>)) {
    let mut body = Vec::new();
    members(&mut body, args);
    for word in [id, opcode << 24 | body.len() as u32, 0, 0] {
        out.extend(word.to_ne_bytes());
    }
    out.extend(body);
}

enum Pod<'a> {
    Int(u32),
    /// None for a missing string, or one that isn't UTF-8.
    Str(Option<&'a str>),
    Struct(Pods<'a>),
    Other,
}

/// A struct's members, one POD at a time.
struct Pods<'a>(&'a [u8]);

impl<'a> Iterator for Pods<'a> {
    type Item = Pod<'a>;

    fn next(&mut self) -> Option<Pod<'a>> {
        let data: &'a [u8] = self.0;
        let word = |at: usize| Some(u32::from_ne_bytes(data.get(at..at + 4)?.try_into().ok()?));
        let (size, kind) = (word(0)? as usize, word(4)?);
        let body = data.get(8..8 + size)?;
        self.0 = data.get((8 + size).next_multiple_of(8)..).unwrap_or_default();
        Some(match kind {
            ID | INT => Pod::Int(word(8)?),
            STRING => Pod::Str(body.split(|&b| b == 0).next().and_then(|s| std::str::from_utf8(s).ok())),
            NONE => Pod::Str(None),
            STRUCT => Pod::Struct(Pods(body)),
            _ => Pod::Other,
        })
    }
}

/// A Global event: the id, permissions, interface, version and a dictionary of properties.
fn global(mut args: Pods) -> Option<(u32, Global)> {
    let (Pod::Int(id), _, Pod::Str(Some(kind)), _, Pod::Struct(mut dict)) = (args.next()?, args.next()?, args.next()?, args.next()?, args.next()?) else {
        return None;
    };
    dict.next();
    let mut props = HashMap::new();
    while let (Some(Pod::Str(Some(key))), Some(Pod::Str(value))) = (dict.next(), dict.next()) {
        props.insert(key.to_string(), value.unwrap_or_default().to_string());
    }
    let kind = kind.strip_prefix("PipeWire:Interface:").unwrap_or(kind).to_string();
    Some((id, Global { kind, props }))
}

fn socket() -> Option<PathBuf> {
    let name = std::env::var_os("PIPEWIRE_REMOTE").unwrap_or_else(|| "pipewire-0".into());
    let dir = std::env::var_os("PIPEWIRE_RUNTIME_DIR").or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))?;
    Some(PathBuf::from(dir).join(name))
}

struct Follower {
    path: PathBuf,
    changed: Box<dyn Fn(&Graph)>,
    connected: Cell<bool>,
    failures: Cell<u32>,
    retry: slint::Timer,
}

/// Reads the registry until PipeWire goes away, keeping `graph` and calling `changed` after
/// each batch of messages that touched it.
async fn session(f: &Follower, graph: &mut Graph) -> io::Result<()> {
    let stream = Async::<UnixStream>::connect(&f.path).await?;
    let mut out = Vec::new();
    message(&mut out, CORE, HELLO, |a| int(a, 3));
    message(&mut out, CLIENT, UPDATE_PROPERTIES, |a| {
        members(a, |dict| {
            int(dict, 1);
            string(dict, "application.name");
            string(dict, "Speshell");
        })
    });
    message(&mut out, CORE, GET_REGISTRY, |a| {
        int(a, 3);
        int(a, REGISTRY);
    });
    (&stream).write_all(&out).await?;
    let (mut buf, mut chunk) = (Vec::new(), vec![0u8; 16384]);
    loop {
        let n = (&stream).read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        let (mut at, mut changed, mut reply) = (0, false, Vec::new());
        while let Some(head) = buf.get(at..at + 16) {
            let word = |i: usize| u32::from_ne_bytes(head[i..i + 4].try_into().unwrap());
            let (id, opcode, size) = (word(0), word(4) >> 24, (word(4) & 0xff_ffff) as usize);
            let Some(body) = buf.get(at + 16..at + 16 + size) else { break };
            at += 16 + size;
            // A footer may follow the arguments; nothing here needs it.
            let Some(Pod::Struct(mut args)) = Pods(body).next() else { continue };
            match (id, opcode) {
                (CORE, PING) => {
                    if let (Some(Pod::Int(id)), Some(Pod::Int(seq))) = (args.next(), args.next()) {
                        message(&mut reply, CORE, PONG, |a| {
                            int(a, id);
                            int(a, seq);
                        });
                    }
                }
                (REGISTRY, GLOBAL) => {
                    if let Some((id, global)) = global(args) {
                        graph.insert(id, global);
                        changed = true;
                    }
                }
                (REGISTRY, GLOBAL_REMOVE) => {
                    if let Some(Pod::Int(id)) = args.next() {
                        changed |= graph.remove(&id).is_some();
                    }
                }
                _ => {}
            }
        }
        buf.drain(..at);
        if !reply.is_empty() {
            (&stream).write_all(&reply).await?;
        }
        if changed {
            (f.changed)(graph);
        }
    }
}

fn connect(f: &Rc<Follower>) {
    if f.connected.replace(true) {
        return;
    }
    let f = f.clone();
    let _ = slint::spawn_local(async move {
        let mut graph = Graph::new();
        let result = session(&f, &mut graph).await;
        f.connected.set(false);
        let failures = if graph.is_empty() { f.failures.get() + 1 } else { 0 };
        f.failures.set(failures);
        if failures == 0 {
            (f.changed)(&Graph::new());
        }
        if let Err(e) = result
            && failures <= 1
        {
            eprintln!("speshell: pipewire: {}: {e}", f.path.display());
        }
        let again = f.clone();
        f.retry.start(slint::TimerMode::SingleShot, Duration::from_millis(500 << failures.min(6)), move || connect(&again));
    });
}

/// Calls `changed` with the whole graph whenever objects come or go, and with an empty one
/// once PipeWire goes away. Each call keeps its own connection.
pub fn follow(changed: impl Fn(&Graph) + 'static) {
    let Some(path) = socket() else { return };
    let f = Rc::new(Follower { path, changed: Box::new(changed), connected: Cell::new(false), failures: Cell::new(0), retry: slint::Timer::default() });
    // Unless systemd holds it, PipeWire makes its socket anew when it starts again.
    if let (Some(dir), Some(name)) = (f.path.parent(), f.path.file_name()) {
        let again = f.clone();
        watch::file(dir, name.to_owned(), move || connect(&again));
    }
    connect(&f);
}
