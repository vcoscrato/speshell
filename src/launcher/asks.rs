//! What the shell does when the launcher is asked for it by name: "mute", "lock", a speaker, a meeting. A feature
//! lists its own in an `asks` function, for as long as the launcher is open.

use std::rc::Rc;

use super::apps::{Extra, Found};
use super::search::{Action, ResultRow, row};
use crate::LauncherScope as Scope;
use crate::notifications::osd;

pub type Run = Rc<dyn Fn() -> Result<(), String>>;

pub struct Ask {
    icon: &'static str,
    title: String,
    /// On its button.
    does: &'static str,
    /// What finds it, when that isn't its title, and other words for it.
    name: Option<String>,
    words: String,
    about: String,
    sure: bool,
    found: Found,
    run: Run,
}

impl Ask {
    pub fn new(icon: &'static str, title: impl Into<String>, does: &'static str, run: impl Fn() -> Result<(), String> + 'static) -> Self {
        let (title, run) = (title.into(), Rc::new(run));
        Self { icon, title, does, name: None, words: String::new(), about: String::new(), sure: false, found: Found::Asked, run }
    }

    /// Something that is on or off. The OSD says when it changed.
    pub fn switch(icon: &'static str, title: &'static str, on: bool, set: impl Fn(bool) -> Result<(), String> + 'static) -> Self {
        let flip = move || {
            set(!on)?;
            osd::show(icon, &format!("{title} {}", if on { "off" } else { "on" }), "");
            Ok(())
        };
        Self::new(icon, title, if on { "Turn off" } else { "Turn on" }, flip).about(if on { "On" } else { "Off" })
    }

    pub fn about(self, about: impl Into<String>) -> Self {
        Self { about: about.into(), ..self }
    }

    pub fn words(self, words: impl Into<String>) -> Self {
        Self { words: words.into(), ..self }
    }

    pub fn named(self, name: impl Into<String>) -> Self {
        Self { name: Some(name.into()), ..self }
    }

    /// Found by how its words begin only, as a title someone wrote is.
    pub fn written(self) -> Self {
        Self { found: Found::Written, ..self }
    }

    /// Waits for a second Enter, as it can't be undone.
    pub fn sure(self) -> Self {
        Self { sure: true, ..self }
    }

    pub(super) fn row(&self) -> ResultRow {
        let (mut result, entry) = row(&self.title, &self.about, self.icon, "ASK", Action::Ask { sure: self.sure, run: self.run.clone() });
        result.primary = self.does.into();
        (result, entry)
    }

    /// The first listed comes first among equals.
    fn extra(self, at: usize) -> Extra {
        let name = self.name.as_ref().unwrap_or(&self.title);
        Extra::new(Scope::All, self.row(), format!("ask:{name}"), name, "", &self.words, -(at as f64) / 100.0).when(self.found)
    }
}

pub(super) fn all() -> impl Iterator<Item = Extra> {
    let features = [
        crate::power::asks(),
        crate::display::asks(),
        crate::notifications::asks(),
        crate::audio::sound::asks(),
        crate::audio::media::asks(),
        crate::network::asks(),
        crate::clock::asks(),
    ];
    features.into_iter().flatten().enumerate().map(|(at, ask)| ask.extra(at))
}
