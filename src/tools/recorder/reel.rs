//! The encoded pictures and sound as they come, into a movie or with only the last seconds of them kept.

use std::{
    collections::VecDeque,
    error::Error,
    path::{Path, PathBuf},
};

use gstreamer::{self as gst, ClockTime, MessageType, MessageView, prelude::*};
use gstreamer_app::AppSrc;

use super::KEPT;

pub(super) type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// How far the sound may be behind the pictures before it counts as gone.
const LAG: ClockTime = ClockTime::from_seconds(1);
/// A packet of Opus, and one with nothing to hear.
const PACKET: ClockTime = ClockTime::from_mseconds(20);
const SILENCE: [u8; 3] = [0xfc, 0xff, 0xfe];
const SOUND: &str = "audio/x-opus,rate=48000,channels=2,channel-mapping-family=0,stream-count=1,coupled-count=1";
/// How long the end of a movie may take to write.
const WRITTEN: ClockTime = ClockTime::from_seconds(60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Track {
    Pictures,
    Sound,
}

/// An encoded picture, or a packet of sound.
#[derive(Clone)]
struct Piece {
    track: Track,
    at: ClockTime,
    buffer: gst::Buffer,
}

impl Piece {
    /// Whether a movie can begin with it: a picture that doesn't build on those before.
    fn begins(&self) -> bool {
        self.track == Track::Pictures && !self.buffer.flags().contains(gst::BufferFlags::DELTA_UNIT)
    }
}

pub(super) struct Reel {
    /// Where all of it goes, if it does.
    file: Option<PathBuf>,
    movie: Option<Movie>,
    kept: VecDeque<Piece>,
    /// What the pictures are like, once there are any.
    caps: Option<gst::Caps>,
    /// Until when there is sound.
    heard: ClockTime,
    /// Whether it is silence that was put in.
    deaf: bool,
}

impl Reel {
    pub fn new(file: Option<PathBuf>) -> Self {
        Self { file, movie: None, kept: VecDeque::new(), caps: None, heard: ClockTime::ZERO, deaf: false }
    }

    pub fn begun(&self) -> bool {
        self.caps.is_some()
    }

    /// Whether the sound stays away. What plays nothing gives sound too.
    pub fn is_deaf(&self) -> bool {
        self.deaf
    }

    pub fn add(&mut self, track: Track, sample: &gst::Sample) -> Result<()> {
        let (buffer, caps) = (sample.buffer_owned().ok_or("an empty sample")?, sample.caps_owned().ok_or("a sample of nothing")?);
        // An encoder may count from somewhere else, which its segment tells.
        let segment = sample.segment().and_then(|segment| segment.downcast_ref::<ClockTime>());
        let at = segment.and_then(|segment| segment.to_running_time(buffer.pts()?)).ok_or("a sample without a time")?;
        match track {
            Track::Pictures => {
                if self.caps.is_none() {
                    self.heard = at;
                    self.movie = self.file.as_deref().map(|file| Movie::new(file, &caps, at)).transpose()?;
                    self.caps = Some(caps);
                }
                // The movie has both or waits, and what plays the sound may be gone.
                while self.heard + LAG < at {
                    let mut silence = gst::Buffer::from_slice(SILENCE);
                    silence.get_mut().expect("a new buffer").set_duration(PACKET);
                    self.put(Piece { track: Track::Sound, at: self.heard, buffer: silence })?;
                    self.heard += PACKET;
                    self.deaf = true;
                }
            }
            Track::Sound => {
                if self.caps.is_none() || at + PACKET / 2 < self.heard {
                    return Ok(());
                }
                self.heard = at + buffer.duration().unwrap_or(PACKET);
                self.deaf = false;
            }
        }
        self.put(Piece { track, at, buffer })
    }

    fn put(&mut self, piece: Piece) -> Result<()> {
        if let Some(movie) = &self.movie {
            return movie.add(&piece);
        }
        let now = piece.at;
        self.kept.push_back(piece);
        while let Some(next) = self.kept.iter().skip(1).position(Piece::begins).map(|i| i + 1)
            && self.kept[next].at + ClockTime::from_seconds(KEPT.into()) <= now
        {
            self.kept.drain(..next);
        }
        Ok(())
    }

    /// Whether what it writes to still takes it.
    pub fn check(&self) -> Result<()> {
        self.movie.as_ref().map_or(Ok(()), |movie| check(&movie.pipeline))
    }

    /// The last seconds, to write to a file wherever there is time for it.
    pub fn clip(&self) -> impl FnOnce(&Path) -> Result<()> + Send + 'static {
        let (kept, caps) = (self.kept.clone(), self.caps.clone());
        move |file| {
            let (Some(first), Some(caps)) = (kept.front(), caps) else { return Err("There is nothing to save yet.".into()) };
            let movie = Movie::new(file, &caps, first.at)?;
            kept.iter().try_for_each(|piece| movie.add(piece))?;
            movie.finish()
        }
    }

    /// Ends the movie. The file it is in, if there is one.
    pub fn finish(&mut self) -> Result<Option<PathBuf>> {
        let Some(movie) = self.movie.take() else { return Ok(None) };
        movie.finish()?;
        Ok(self.file.take())
    }
}

/// An MP4 file. It can be played up to its last second even when nobody gets to finish it.
struct Movie {
    pipeline: gst::Pipeline,
    pictures: AppSrc,
    sound: AppSrc,
    begins: ClockTime,
}

impl Movie {
    fn new(file: &Path, caps: &gst::Caps, begins: ClockTime) -> Result<Self> {
        let line = "mp4mux name=movie fragment-duration=1000 fragment-mode=first-moov-then-finalise ! filesink name=file \
                    appsrc name=pictures format=time ! movie.video_0 appsrc name=sound format=time ! movie.audio_0";
        let pipeline = pipeline(line)?;
        let (pictures, sound) = (named::<AppSrc>(&pipeline, "pictures"), named::<AppSrc>(&pipeline, "sound"));
        pictures.set_caps(Some(caps));
        sound.set_caps(Some(&SOUND.parse()?));
        named::<gst::Element>(&pipeline, "file").set_property("location", file);
        let movie = Self { pipeline, pictures, sound, begins };
        movie.pipeline.set_state(gst::State::Playing)?;
        Ok(movie)
    }

    fn add(&self, piece: &Piece) -> Result<()> {
        // Some sound is from before the first picture.
        let Some(at) = piece.at.checked_sub(self.begins) else { return Ok(()) };
        let mut buffer = piece.buffer.copy();
        let new = buffer.make_mut();
        new.set_pts(at);
        new.set_dts(at);
        let to = if piece.track == Track::Pictures { &self.pictures } else { &self.sound };
        if to.push_buffer(buffer).is_err() {
            check(&self.pipeline)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        // What failed before is what counts.
        let _ = (self.pictures.end_of_stream(), self.sound.end_of_stream());
        drain(&self.pipeline, WRITTEN)
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

pub(super) fn pipeline(line: &str) -> Result<gst::Pipeline> {
    gst::parse::launch(line)?.downcast().map_err(|_| "not a pipeline".into())
}

/// An element by the name its pipeline's line gives it.
pub(super) fn named<T: IsA<gst::Element>>(pipeline: &gst::Pipeline, name: &str) -> T {
    pipeline.by_name(name).and_then(|e| e.downcast().ok()).expect("an element the line names")
}

/// What went wrong in a pipeline, if anything has.
pub(super) fn check(pipeline: &gst::Pipeline) -> Result<()> {
    failure(pipeline, bus(pipeline).pop_filtered(&[MessageType::Error]))
}

/// Waits for the end of what went into a pipeline.
pub(super) fn drain(pipeline: &gst::Pipeline, limit: ClockTime) -> Result<()> {
    let said = bus(pipeline).timed_pop_filtered(limit, &[MessageType::Eos, MessageType::Error]).ok_or("The recording took too long to end.")?;
    failure(pipeline, Some(said))
}

fn failure(pipeline: &gst::Pipeline, said: Option<gst::Message>) -> Result<()> {
    let Some(MessageView::Error(e)) = said.as_ref().map(|said| said.view()) else { return Ok(()) };
    eprintln!("speshell: recorder: {}: {:?}", e.error(), e.debug());
    // It stays, for nobody to wait for an end that won't come.
    let _ = bus(pipeline).post(e.message().to_owned());
    Err(e.error().into())
}

fn bus(pipeline: &gst::Pipeline) -> gst::Bus {
    pipeline.bus().expect("a pipeline has one")
}
