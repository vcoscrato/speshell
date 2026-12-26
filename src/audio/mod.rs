//! Audio: the default speaker and microphone with their devices (sound.rs), and the playing
//! track with its controls (media.rs). Their panels and bar buttons are in the .slint files.
pub mod cues;
pub mod media;
pub(crate) mod sound;

pub fn start() {
    sound::start();
    media::start();
    cues::greet();
}
