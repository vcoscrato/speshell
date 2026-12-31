//! Encodes the pictures of a camera, on the graphics card where it can, and the sound that plays.

use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use gstreamer::{self as gst, ClockTime, ElementFactory, prelude::*};
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use gstreamer_video::UpstreamForceKeyUnitEvent;

use super::{
    lock,
    reel::{Reel, Result, Track, check, drain, named, pipeline},
};
use crate::platform::{
    cuda,
    film::{Camera, TICK},
};

/// Between two pictures that a clip can begin with.
const WHOLE: Duration = Duration::from_secs(2);
/// How long an encoder that works has at most until its first picture.
const FIRST: Duration = Duration::from_secs(3);
/// Between two tries to hear something, while there is no sound at all.
const RETRY: Duration = Duration::from_secs(2);
/// It resamples to this clock, whatever the speakers go by, and moves along when others are chosen.
const SOUND: &str = "pulsesrc device=@DEFAULT_MONITOR@ client-name=Speshell provide-clock=false ! audioconvert ! audioresample \
                     ! audio/x-raw,rate=48000,channels=2 ! opusenc bitrate=160000 ! appsink name=out sync=false";

/// What comes after it works beside what is before, for the two to take a tick each.
const BESIDE: &str = "queue max-size-buffers=2 max-size-bytes=0 max-size-time=0";
/// As a movie has them.
const H264: &str = "video/x-h264,profile=high ! h264parse ! video/x-h264,stream-format=avc,alignment=au";
const H265: &str = "h265parse ! video/x-h265,stream-format=hvc1,alignment=au";

pub(super) struct Encoder {
    pictures: gst::Pipeline,
    input: AppSrc,
    sound: gst::Pipeline,
    /// When it last began to listen.
    listened: Instant,
    reel: Arc<Mutex<Reel>>,
    clock: gst::Clock,
    began: ClockTime,
    whole: Instant,
}

impl Encoder {
    /// Has what it encodes go to `reel`. The first way to do so that works with this picture is it.
    pub fn start(camera: &Camera, picture: &gst::Buffer, reel: &Arc<Mutex<Reel>>) -> Result<Self> {
        let caps = camera.caps().ok_or("no picture yet")?;
        let patient = camera.card().filter(|card| card.nvidia).and_then(|_| cuda::patient());
        let mut why = "No encoder is installed for this.".into();
        for way in ways(camera, caps) {
            match Self::new(&way, caps, patient.as_ref(), reel).and_then(|encoder| encoder.tried(picture)) {
                Ok(encoder) => return Ok(encoder),
                Err(e) => {
                    eprintln!("speshell: recorder: {way}: {e}");
                    why = e;
                }
            }
        }
        Err(why)
    }

    fn new(way: &str, caps: &gst::Caps, patient: Option<&gst::Context>, reel: &Arc<Mutex<Reel>>) -> Result<Self> {
        let line = format!("appsrc name=in is-live=true format=time max-buffers=3 max-bytes=0 leaky-type=downstream ! {way} ! appsink name=out sync=false");
        let (pictures, sound) = (pipeline(&line)?, pipeline(SOUND)?);
        patient.into_iter().for_each(|context| pictures.set_context(context));
        let input: AppSrc = named(&pictures, "in");
        input.set_caps(Some(caps));
        let clock = gst::SystemClock::obtain();
        let began = clock.time();
        for (pipeline, track) in [(&pictures, Track::Pictures), (&sound, Track::Sound)] {
            // Both go by one time.
            pipeline.use_clock(Some(&clock));
            pipeline.set_start_time(ClockTime::NONE);
            pipeline.set_base_time(began);
            let reel = reel.clone();
            let collect = move |sink: &AppSink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                // The reel's own check says what is wrong.
                lock(&reel).add(track, &sample).map(|()| gst::FlowSuccess::Ok).map_err(|_| gst::FlowError::Error)
            };
            named::<AppSink>(pipeline, "out").set_callbacks(AppSinkCallbacks::builder().new_sample(collect).build());
        }
        let encoder = Self { pictures, input, sound, listened: Instant::now(), reel: reel.clone(), clock, began, whole: Instant::now() };
        encoder.pictures.set_state(gst::State::Playing)?;
        // A computer may have none.
        let _ = encoder.sound.set_state(gst::State::Playing);
        Ok(encoder)
    }

    fn tried(mut self, picture: &gst::Buffer) -> Result<Self> {
        let late = Instant::now() + FIRST;
        while !lock(&self.reel).begun() {
            if Instant::now() > late {
                return Err("The encoder gives nothing.".into());
            }
            self.push(picture, Instant::now());
            thread::sleep(TICK);
            self.check()?;
        }
        Ok(self)
    }

    /// Encodes a picture as that of a moment that was just now.
    pub fn push(&mut self, picture: &gst::Buffer, at: Instant) {
        if self.whole.elapsed() > WHOLE {
            self.whole = Instant::now();
            named::<AppSink>(&self.pictures, "out").send_event(UpstreamForceKeyUnitEvent::builder().all_headers(true).build());
        }
        let mut picture = picture.copy();
        let ago = ClockTime::from_nseconds(at.elapsed().as_nanos() as u64);
        picture.make_mut().set_pts(self.clock.time().saturating_sub(self.began + ago));
        // The next check says why, when it takes no more.
        let _ = self.input.push_buffer(picture);
    }

    /// Whether all still gets to where it goes. The sound may come and go, as the server that has it does.
    pub fn check(&mut self) -> Result<()> {
        if lock(&self.reel).is_deaf() && self.listened.elapsed() > RETRY {
            self.listened = Instant::now();
            let _ = self.sound.set_state(gst::State::Null).and_then(|_| self.sound.set_state(gst::State::Playing));
        }
        lock(&self.reel).check()?;
        check(&self.pictures)
    }

    /// Waits until all it was given is encoded.
    pub fn finish(self) -> Result<()> {
        self.input.end_of_stream()?;
        drain(&self.pictures, ClockTime::from_seconds(5))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        for pipeline in [&self.pictures, &self.sound] {
            let _ = pipeline.set_state(gst::State::Null);
        }
    }
}

/// The ways to encode what a camera films, the best first.
fn ways(camera: &Camera, caps: &gst::Caps) -> Vec<String> {
    let size = caps.structure(0).map(|s| (s.get::<i32>("width").unwrap_or(0), s.get::<i32>("height").unwrap_or(0))).unwrap_or_default();
    let wanted = gst::Caps::builder("video/x-raw").field("format", "NV12").field("width", size.0).field("height", size.1).build();
    // Each has sizes it can't do.
    let fits = |name: &str| ElementFactory::find(name).is_some_and(|e| e.can_sink_any_caps(&wanted));
    let slow = format!("x264enc pass=quant quantizer=21 speed-preset=veryfast tune=zerolatency ! {H264}");
    let Some(card) = camera.card() else {
        return vec![format!("videoconvertscale ! video/x-raw,format=NV12,colorimetry=bt709 ! {BESIDE} ! {slow}")];
    };
    let through_gl = format!("glupload ! glcolorconvert ! video/x-raw(memory:GLMemory),format=NV12,colorimetry=bt709 ! {BESIDE}");
    // The first card's elements don't have its name in theirs.
    let of_card = |what: &str| {
        let named = format!("va{}{what}", card.node);
        if ElementFactory::find(&named).is_some() { named } else { format!("va{what}") }
    };
    let on_card: Vec<(String, String, &str)> = if card.nvidia {
        let quality = "preset=p4 rc-mode=vbr const-quality=21 max-bitrate=80000";
        [("nvh264enc", H264), ("nvh265enc", H265)].map(|(name, movie)| (name.into(), format!("{through_gl} ! {name} {quality}"), movie)).into()
    } else {
        let convert = format!("{} ! video/x-raw(memory:VAMemory),format=NV12,colorimetry=bt709 ! {BESIDE}", of_card("postproc"));
        // Some Intel cards have only the `lp` ones.
        let all = [("h264enc", H264), ("h264lpenc", H264), ("h265enc", H265), ("h265lpenc", H265)];
        all.map(|(what, movie)| (of_card(what), format!("{convert} ! {} rate-control=cqp qpi=21 qpp=23", of_card(what)), movie)).into()
    };
    let on_card = on_card.into_iter().filter(|(name, ..)| fits(name)).map(|(_, encode, movie)| format!("{encode} ! {movie}"));
    on_card.chain([format!("{through_gl} ! gldownload ! {slow}")]).collect()
}
