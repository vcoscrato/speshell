//! Audio: the default speaker and microphone with their devices (sound.rs), the volume of each
//! app (apps.rs), and the playing track with its controls (media.rs). Their panels and bar buttons are in the .slint files.
mod apps;
pub mod cues;
pub mod media;
pub(crate) mod sound;

pub fn start() {
    sound::start();
    media::start();
    cues::greet();
}
