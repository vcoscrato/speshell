//! A connection to pipewire-pulse in PulseAudio's native protocol: requests with their answers, and word of what
//! changed, which sound.rs hears.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
};

use async_io::Async;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use pulseaudio::protocol::{self as pa, Command, CommandTag, SubscriptionMask, TagStructRead};

use super::sound;

type Reply = Result<Vec<u8>, String>;

pub(super) struct Conn {
    stream: Async<UnixStream>,
    version: Cell<u16>,
    seq: Cell<u32>,
    pending: RefCell<HashMap<u32, async_channel::Sender<Reply>>>,
    out: RefCell<Vec<u8>>,
    writing: Cell<bool>,
}

impl Conn {
    pub(super) fn send(self: &Rc<Self>, command: &Command) -> async_channel::Receiver<Reply> {
        let seq = self.seq.get();
        self.seq.set(seq.wrapping_add(1) & 0x7fff_ffff);
        let (tx, rx) = async_channel::bounded(1);
        if pa::write_command_message(&mut *self.out.borrow_mut(), seq, command, self.version.get()).is_err() {
            let _ = tx.try_send(Err("could not encode the request".into()));
            return rx;
        }
        self.pending.borrow_mut().insert(seq, tx);
        if !self.writing.replace(true) {
            let this = self.clone();
            let _ = slint::spawn_local(async move {
                loop {
                    let chunk = std::mem::take(&mut *this.out.borrow_mut());
                    if chunk.is_empty() || (&this.stream).write_all(&chunk).await.is_err() {
                        break;
                    }
                }
                this.writing.set(false);
            });
        }
        rx
    }

    async fn call(self: &Rc<Self>, command: Command) -> Reply {
        self.send(&command).recv().await.unwrap_or_else(|_| Err("the sound server went away".into()))
    }

    pub(super) async fn request<T: TagStructRead>(self: &Rc<Self>, command: Command) -> Result<T, String> {
        let payload = self.call(command).await?;
        let version = self.version.get();
        T::read(&mut pa::TagStructReader::new(&mut payload.as_slice(), version), version).map_err(|e| e.to_string())
    }

    fn answer(&self, seq: u32, reply: Reply) {
        if let Some(tx) = self.pending.borrow_mut().remove(&seq) {
            let _ = tx.try_send(reply);
        }
    }

    async fn read(self: Rc<Self>) {
        let mut head = [0u8; pa::DESCRIPTOR_SIZE];
        while (&self.stream).read_exact(&mut head).await.is_ok() {
            let Ok(descriptor) = pa::read_descriptor(&mut head.as_slice()) else { break };
            if descriptor.length as usize > pa::MAX_MEMBLOCKQ_LENGTH {
                break;
            }
            let mut body = vec![0u8; descriptor.length as usize];
            if (&self.stream).read_exact(&mut body).await.is_err() {
                break;
            }
            if descriptor.channel != u32::MAX {
                continue;
            }
            let mut rest = body.as_slice();
            let mut ts = pa::TagStructReader::new(&mut rest, self.version.get());
            let (Ok(tag), Ok(seq)) = (ts.read_enum::<CommandTag>(), ts.read_u32()) else { continue };
            match tag {
                CommandTag::Error => self.answer(seq, Err(format!("server error {}", ts.read_u32().unwrap_or(0)))),
                CommandTag::SubscribeEvent => {
                    if let Ok(event) = ts.read::<pa::SubscriptionEvent>() {
                        sound::heard(event.event_facility);
                    }
                }
                CommandTag::Reply => self.answer(seq, Ok(rest.to_vec())),
                _ => {}
            }
        }
        self.pending.borrow_mut().clear();
        sound::lost(&self);
    }
}

/// Where the server listens.
pub(super) fn socket() -> Option<PathBuf> {
    if let Some(path) = std::env::var("PULSE_SERVER").ok().and_then(|s| s.strip_prefix("unix:").map(PathBuf::from)) {
        return Some(path);
    }
    let dir =
        std::env::var_os("PULSE_RUNTIME_PATH").map(PathBuf::from).or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("pulse")))?;
    Some(dir.join("native"))
}

pub(super) async fn connect() -> Result<Rc<Conn>, String> {
    let path = socket().ok_or("no PulseAudio socket")?;
    let stream = Async::<UnixStream>::connect(&path).await.map_err(|e| format!("{}: {e}", path.display()))?;
    let conn = Rc::new(Conn {
        stream,
        version: Cell::new(pa::MAX_VERSION),
        seq: Cell::new(0),
        pending: RefCell::default(),
        out: RefCell::default(),
        writing: Cell::new(false),
    });
    let _ = slint::spawn_local(conn.clone().read());
    let cookie = pulseaudio::cookie_path_from_env().and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| vec![0; 256]);
    let auth: pa::AuthReply =
        conn.request(Command::Auth(pa::AuthParams { version: pa::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie })).await?;
    conn.version.set(auth.version.min(pa::MAX_VERSION));
    let mut props = pa::Props::new();
    props.set(pa::Prop::ApplicationName, c"Speshell");
    props.set(pa::Prop::ApplicationId, c"speshell");
    let _: pa::SetClientNameReply = conn.request(Command::SetClientName(props)).await?;
    let heard = SubscriptionMask::SINK | SubscriptionMask::SOURCE | SubscriptionMask::SERVER | SubscriptionMask::SINK_INPUT;
    conn.call(Command::Subscribe(heard)).await?;
    Ok(conn)
}
