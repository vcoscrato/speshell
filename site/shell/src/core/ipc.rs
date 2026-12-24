//! The shell's commands, which the page gives as `speshell msg` does.
use crate::core::settings;

pub struct Command {
    pub name: &'static str,
    pub usage: &'static str,
    run: fn(&str) -> Option<String>,
    /// For `speshell NAME ARGS` as well.
    pub alone: Option<&'static str>,
}

impl Command {
    pub const fn new(name: &'static str, usage: &'static str, run: fn(&str) -> Option<String>) -> Self {
        Self { name, usage, run, alone: None }
    }

    pub const fn public(self, alone: &'static str) -> Self {
        Self { alone: Some(alone), ..self }
    }

    pub const fn early(self) -> Self {
        self
    }
}

pub const SWITCH: &str = "[get | on | off | toggle]";

pub fn switch(args: &str, on: bool, set: impl FnOnce(bool) -> Result<(), String>) -> Option<String> {
    let word = |on: bool| if on { "on" } else { "off" }.to_string();
    let want = match args {
        "" | "get" => return Some(word(on)),
        "on" => true,
        "off" => false,
        "toggle" => !on,
        _ => return None,
    };
    Some(set(want).map_or_else(|e| format!("error: {e}"), |()| word(want)))
}

pub const COMMANDS: &[Command] = &[
    crate::launcher::COMMAND,
    crate::notes::COMMAND,
    crate::lock::COMMAND,
    crate::bar::panels::COMMAND,
    crate::clock::timers::COMMAND,
    crate::tools::COMMAND,
    crate::display::BRIGHTNESS,
    crate::power::AWAKE,
    crate::network::AIRPLANE,
    crate::display::NIGHTLIGHT,
    crate::themes::THEME,
    crate::themes::WALLPAPER,
    crate::clipboard::COMMAND,
    settings::COMMAND,
    crate::power::MODE,
    crate::notifications::osd::COMMAND,
    crate::notifications::COMMAND,
    crate::audio::VOLUME,
    crate::audio::MIC,
    crate::audio::media::COMMAND,
    crate::clock::COMMAND,
    crate::weather::COMMAND,
];

/// Runs `NAME ARGS` and gives its answer.
pub fn answer(line: &str) -> String {
    let (name, args) = line.trim().split_once(' ').map_or((line.trim(), ""), |(name, args)| (name, args.trim()));
    let Some(command) = COMMANDS.iter().find(|c| c.name == name) else {
        return format!("error: no command {name}");
    };
    (command.run)(args).unwrap_or_else(|| format!("usage: speshell {name} {}", command.usage))
}
