//! The recorder itself: a child of this executable that films the screen until it is told to stop. It outlives the shell
//! that started it, and the next one finds it by its socket, where they talk in lines of JSON.

use std::{
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::AsFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use gstreamer as gst;
use serde::{Deserialize, Serialize};

use super::{
    encoder::Encoder,
    lock,
    reel::{Reel, Result},
};
use crate::platform::film::{Area, Camera, TICK};

/// What to film.
#[derive(Serialize, Deserialize)]
pub(super) struct Order {
    pub screen: String,
    pub area: Option<Area>,
    /// Where all of it goes. None keeps the last seconds in memory, for clips.
    pub file: Option<PathBuf>,
}

/// What the shell asks for.
#[derive(Serialize, Deserialize)]
pub(super) enum Ask {
    Stop,
    /// A clip of the last seconds, to this file.
    Save(PathBuf),
    /// Whether to stay with the picture it has.
    Hold(bool),
}

/// What the recorder has to say.
#[derive(Serialize, Deserialize)]
pub(super) enum News {
    /// It stays with the picture it has.
    Held,
    Saved(PathBuf),
    Failed(String),
    /// Nothing comes after it.
    Ended,
}

/// How long a picture stays without a new one before it is filmed again.
const STILL: Duration = Duration::from_secs(1);
/// How long a screen has for its first picture.
const FIRST: Duration = Duration::from_secs(5);

/// Films what the JSON in `order` says. The socket comes as the standard input, already listening.
pub(crate) fn run(order: &str) {
    let shell = Shell::default();
    let filmed = (|| {
        let order = serde_json::from_str(order)?;
        gst::init()?;
        film(order, &shell)
    })();
    match filmed {
        Ok(Some(file)) => shell.tell(&News::Saved(file)),
        Ok(None) => {}
        Err(e) => shell.tell(&News::Failed(e.to_string())),
    }
    shell.tell(&News::Ended);
}

/// The shell of the moment.
#[derive(Clone, Default)]
struct Shell(Arc<Mutex<Option<UnixStream>>>);

impl Shell {
    /// It may be gone, and the next not here yet.
    fn tell(&self, news: &News) {
        let line = serde_json::to_string(news).expect("plain news") + "\n";
        let _ = lock(&self.0).as_mut().map(|shell| shell.write_all(line.as_bytes()));
    }

    /// What it asks for, from one shell after another.
    fn listen(&self) -> io::Result<Receiver<Ask>> {
        let socket = UnixListener::from(io::stdin().as_fd().try_clone_to_owned()?);
        let (asks, asked) = channel();
        let shell = self.clone();
        thread::spawn(move || {
            for stream in socket.incoming().flatten() {
                *lock(&shell.0) = stream.try_clone().ok();
                let lines = BufReader::new(stream).lines().map_while(io::Result::ok);
                lines.filter_map(|line| serde_json::from_str(&line).ok()).for_each(|ask| _ = asks.send(ask));
                // A shell that goes no longer looks at the screens.
                let _ = asks.send(Ask::Hold(false));
            }
        });
        Ok(asked)
    }
}

/// Films until it is asked to stop. The file it is in, if it is to be in one.
fn film(order: Order, shell: &Shell) -> Result<Option<PathBuf>> {
    let asked = shell.listen()?;
    let mut recorder = Recorder::start(order, shell)?;
    let filmed = recorder.film(&asked);
    // What there is gets its end, whatever happened.
    let file = recorder.finish();
    filmed.and(file)
}

struct Recorder<'a> {
    shell: &'a Shell,
    camera: Camera,
    /// The last one.
    picture: gst::Buffer,
    encoder: Encoder,
    reel: Arc<Mutex<Reel>>,
    /// Those being written.
    clips: Vec<JoinHandle<()>>,
}

impl<'a> Recorder<'a> {
    fn start(order: Order, shell: &'a Shell) -> Result<Self> {
        let mut camera = Camera::new(order.screen, order.area)?;
        let (picture, _) = camera.shoot(Instant::now() + FIRST)?.ok_or("The screen gives no picture.")?;
        let reel = Arc::new(Mutex::new(Reel::new(order.file)));
        let encoder = Encoder::start(&camera, &picture, &reel)?;
        Ok(Self { shell, camera, picture, encoder, reel, clips: Vec::new() })
    }

    fn film(&mut self, asked: &Receiver<Ask>) -> Result<()> {
        let (mut held, mut last) = (false, Instant::now());
        loop {
            while let Ok(ask) = asked.try_recv() {
                match ask {
                    Ask::Stop => return Ok(()),
                    Ask::Save(file) => self.save(file),
                    Ask::Hold(hold) => {
                        held = hold;
                        if held {
                            self.camera.rest()?;
                            self.shell.tell(&News::Held);
                        }
                    }
                }
            }
            if held {
                thread::sleep(TICK);
            } else if let Some((picture, at)) = self.camera.shoot(Instant::now() + TICK)? {
                // Those that waited for one change come at once.
                last = at.max(last + TICK / 2);
                self.picture = picture;
                self.encoder.push(&self.picture, last);
            }
            if last.elapsed() > STILL {
                last = Instant::now();
                self.encoder.push(&self.picture, last);
            }
            self.encoder.check()?;
        }
    }

    /// Writes a clip beside the filming.
    fn save(&mut self, file: PathBuf) {
        let (write, shell) = (lock(&self.reel).clip(), self.shell.clone());
        self.clips.push(thread::spawn(move || shell.tell(&write(&file).map_or_else(|e| News::Failed(e.to_string()), |()| News::Saved(file)))));
    }

    fn finish(mut self) -> Result<Option<PathBuf>> {
        // The last picture stays until now.
        self.encoder.push(&self.picture, Instant::now());
        let encoded = self.encoder.finish();
        let file = lock(&self.reel).finish();
        self.clips.into_iter().for_each(|clip| _ = clip.join());
        encoded.and(file)
    }
}
