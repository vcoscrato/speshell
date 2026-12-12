//! Strict INI parsing, typed settings and defaults. Themes use the same INI reader.

/// A problem in config.ini: where (`$`, `$[Section]` or `$[Section].key`), on which
/// line (0 for the file as a whole), and what.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub path: String,
    pub line: usize,
    pub message: String,
}

impl Diagnostic {
    pub(super) fn new(path: impl Into<String>, line: usize, message: impl Into<String>) -> Diagnostic {
        Diagnostic { path: path.into(), line, message: message.into() }
    }

    /// "line 4: Expected a whole number.", as the error window lists it.
    pub fn text(&self) -> String {
        let location = if self.line > 0 {
            format!("line {}: ", self.line)
        } else if !self.path.is_empty() && self.path != "$" {
            format!("{}: ", self.path)
        } else {
            String::new()
        };
        format!("{location}{}", self.message)
    }
}

/// A setting that takes one of a few names.
macro_rules! choice {
    ($name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == text)
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            fn read(text: &str, _: &Self) -> Result<Self, String> {
                Self::parse(text).ok_or_else(|| format!("Expected one of: {}.", Self::ALL.iter().map(|v| v.name()).collect::<Vec<_>>().join(", ")))
            }
        }
    };
}

choice!(Shuffle { Off = "off", Wallpaper = "wallpaper", Theme = "theme", Both = "both" });
choice!(BarPosition { Top = "top", Bottom = "bottom" });
choice!(BarOutline { Edges = "edges", Full = "full" });
choice!(PowerMode { Maximum = "maximum", Balanced = "balanced", Saver = "saver" });

#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    pub draw_wallpaper: bool,
    pub text_scale: f64,
    pub launcher_transition_speed: f64,
    pub control_effects_speed: f64,
    pub wallpaper_transition_speed: f64,
    pub shuffle_at_launch: Shuffle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub position: BarPosition,
    pub height: i64,
    pub width: i64,
    pub margin: i64,
    pub gap: i64,
    pub outline: BarOutline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub scroll_step: i64,
    pub quick_switch: Vec<String>,
    pub input_quick_switch: Vec<String>,
    /// A section's own keys, in file order.
    pub device_names: Vec<(String, String)>,
    pub input_device_names: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Launcher {
    pub width: i64,
    pub visible_rows: i64,
    pub search_url: String,
    pub bangs: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    /// "" hides the clock panel's calendar button.
    pub calendar_url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub enabled: bool,
    pub location: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notifications {
    /// -1 shows every toast.
    pub max_visible: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Power {
    pub mode: PowerMode,
    pub saver_on_battery: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub low_level: i64,
    pub critical_level: i64,
}

/// Minutes idle; 0 never.
#[derive(Clone, Debug, PartialEq)]
pub struct Idle {
    pub dim_after: f64,
    pub lock_after: f64,
    pub screen_off_after: f64,
    pub sleep_after: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Backlight {
    pub device: String,
    /// 0 leaves the brightness alone on battery.
    pub battery_percent: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NightLight {
    pub enabled: bool,
    pub temperature: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tools {
    pub ocr_languages: String,
    pub dictation_languages: String,
    pub dictation_vocabulary: String,
    pub dictation_model: String,
    /// Minutes the speech model stays loaded after a dictation; 0 unloads it at once.
    pub dictation_idle_minutes: i64,
}

/// The settings, by section as config.ini has them.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub appearance: Appearance,
    pub bar: Bar,
    pub audio: Audio,
    pub launcher: Launcher,
    pub clock: Clock,
    pub weather: Weather,
    pub notifications: Notifications,
    pub power: Power,
    pub battery: Battery,
    pub idle: Idle,
    pub backlight: Backlight,
    pub night_light: NightLight,
    pub tools: Tools,
}

// ── Parsing ──

/// Accept a byte-order mark before the first section.
pub(super) fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

struct Entry {
    key: String,
    value: String,
    line: usize,
    used: bool,
}

struct Section {
    name: String,
    line: usize,
    entries: Vec<Entry>,
    read: bool,
}

pub struct Ini {
    sections: Vec<Section>,
    errors: Vec<Diagnostic>,
}

impl Ini {
    pub fn read(text: &str) -> Self {
        let mut doc = Self { sections: Vec::new(), errors: Vec::new() };
        // The section keys go to: none before the first, or a repeated one's, whose keys go
        // unread, the header's error standing for them.
        enum Current {
            None,
            Section(usize),
            Skipped,
        }
        let mut current = Current::None;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (i, source) in text.split('\n').enumerate() {
            let source = source.strip_suffix('\r').unwrap_or(source);
            let line = trim(source);
            let number = i + 1;
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                let inner = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|n| !n.is_empty() && !n.contains(']'));
                let Some(inner) = inner else {
                    doc.errors.push(Diagnostic::new("$", number, "Malformed section header."));
                    current = Current::None;
                    continue;
                };
                let name = trim(inner);
                if name.is_empty() {
                    doc.errors.push(Diagnostic::new("$", number, "Section names must not be empty."));
                    current = Current::None;
                    continue;
                }
                if let Some(first) = doc.sections.iter().find(|s| s.name == name) {
                    doc.errors.push(Diagnostic::new("$", number, format!("[{name}] is there already, on line {}.", first.line)));
                    current = Current::Skipped;
                    continue;
                }
                doc.sections.push(Section { name: name.to_string(), line: number, entries: Vec::new(), read: false });
                current = Current::Section(doc.sections.len() - 1);
                continue;
            }
            let section = match current {
                Current::Skipped => continue,
                Current::None => {
                    doc.errors.push(Diagnostic::new("$", number, "Properties must appear inside a section."));
                    continue;
                }
                Current::Section(index) => &mut doc.sections[index],
            };
            let Some((key, value)) = source.split_once('=') else {
                doc.errors.push(Diagnostic::new("$", number, "Expected 'key = value'."));
                continue;
            };
            let key = trim(key);
            if key.is_empty() {
                doc.errors.push(Diagnostic::new("$", number, "Property names must not be empty."));
                continue;
            }
            if let Some(first) = section.entries.iter().find(|e| e.key == key) {
                doc.errors.push(Diagnostic::new("$", number, format!("'{key}' is set already, on line {}.", first.line)));
                continue;
            }
            section.entries.push(Entry { key: key.to_string(), value: trim(value).to_string(), line: number, used: false });
        }
        doc
    }

    pub fn errors(&self) -> Vec<String> {
        self.errors.iter().map(Diagnostic::text).collect()
    }

    pub fn section(&self, name: &str) -> impl Iterator<Item = (&str, &str, usize)> {
        self.sections.iter().find(|s| s.name == name).into_iter().flat_map(|s| &s.entries).map(|e| (e.key.as_str(), e.value.as_str(), e.line))
    }

    pub fn value(&self, section: &str, key: &str) -> &str {
        self.section(section).find(|e| e.0 == key).map_or("", |e| e.1)
    }
}

fn path_for(section: &str, key: &str) -> String {
    format!("$[{section}].{key}")
}

/// A search URL: HTTPS, with exactly one {query} placeholder for what was typed.
fn is_query_url(text: &str) -> bool {
    text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) && text.matches("{query}").count() == 1
}

// ── Readers of a value's text: each returns the value, or what is wrong ──

fn boolean(text: &str, _: &bool) -> Result<bool, String> {
    match text.to_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err("Expected true or false.".into()),
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn in_range<T: PartialOrd + std::fmt::Display>(value: T, min: T, max: T) -> Result<T, String> {
    if min <= value && value <= max { Ok(value) } else { Err(format!("Expected a value from {min} to {max}.")) }
}

fn integer(min: i64, max: i64) -> impl Fn(&str, &i64) -> Result<i64, String> {
    move |text, _| {
        if !digits(text.strip_prefix('-').unwrap_or(text)) {
            return Err("Expected a whole number.".into());
        }
        let value = text.parse().map_err(|_| format!("Expected a value from {min} to {max}."))?;
        in_range(value, min, max)
    }
}

fn real(min: f64, max: f64) -> impl Fn(&str, &f64) -> Result<f64, String> {
    move |text, _| {
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        let well_formed = match unsigned.split_once('.') {
            Some((whole, fraction)) => digits(fraction) && (whole.is_empty() || digits(whole)),
            None => digits(unsigned),
        };
        if !well_formed {
            return Err("Expected a number.".into());
        }
        in_range(text.parse().map_err(|_| "Expected a number.")?, min, max)
    }
}

fn query_url(text: &str, _: &String) -> Result<String, String> {
    if is_query_url(text) { Ok(text.to_string()) } else { Err("URL templates must use HTTPS and contain exactly one {query} placeholder.".into()) }
}

/// Language codes, each passing `valid`, however they're separated, joined by `separator`;
/// none is the fallback.
fn languages(valid: fn(&str) -> bool, separator: &'static str) -> impl Fn(&str, &String) -> Result<String, String> {
    move |text, fallback| {
        let codes: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == ',' || c == '+').filter(|c| !c.is_empty()).collect();
        if let Some(wrong) = codes.iter().find(|c| !valid(c)) {
            return Err(format!("'{wrong}' is not a language code."));
        }
        Ok(if codes.is_empty() { fallback.clone() } else { codes.join(separator) })
    }
}

struct Builder {
    doc: Ini,
    errors: Vec<Diagnostic>,
}

impl Builder {
    fn section(&mut self, name: &str) -> Option<&mut Section> {
        let section = self.doc.sections.iter_mut().find(|s| s.name == name)?;
        section.read = true;
        Some(section)
    }

    /// [section] key as `read` takes its text; `fallback` when it is missing or wrong.
    fn value<T>(&mut self, section: &str, key: &str, fallback: T, read: impl Fn(&str, &T) -> Result<T, String>) -> T {
        let Some(entry) = self.section(section).and_then(|s| s.entries.iter_mut().find(|e| e.key == key)) else { return fallback };
        entry.used = true;
        let line = entry.line;
        match read(&entry.value, &fallback) {
            Ok(v) => v,
            Err(message) => {
                self.errors.push(Diagnostic::new(path_for(section, key), line, message));
                fallback
            }
        }
    }

    fn text(&mut self, section: &str, key: &str, fallback: &str) -> String {
        self.value(section, key, fallback.to_string(), |t, _| Ok(t.to_string()))
    }

    /// A section whose keys are the user's own, as a list's or a map's: its pairs in file
    /// order, but for those `problems` finds fault with.
    fn pairs(&mut self, section: &str, problems: impl Fn(&str, &str) -> Vec<&'static str>) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut errors = Vec::new();
        for entry in self.section(section).map(|s| s.entries.iter_mut()).into_iter().flatten() {
            entry.used = true;
            let wrong = problems(&entry.key, &entry.value);
            if wrong.is_empty() {
                found.push((entry.key.clone(), entry.value.clone()));
            }
            errors.extend(wrong.into_iter().map(|m| Diagnostic::new(path_for(section, &entry.key), entry.line, m)));
        }
        self.errors.extend(errors);
        found
    }

    fn list(&mut self, section: &str) -> Vec<String> {
        self.pairs(section, |_, v| if v.is_empty() { vec!["List entries must not be empty."] } else { vec![] }).into_iter().map(|p| p.1).collect()
    }

    fn map(&mut self, section: &str) -> Vec<(String, String)> {
        self.pairs(section, |_, v| if v.is_empty() { vec!["Value must not be empty."] } else { vec![] })
    }

    /// Every section and key the build didn't read, so a misspelled one doesn't pass unseen.
    fn unknown(&mut self) {
        for section in &self.doc.sections {
            if !section.read {
                self.errors.push(Diagnostic::new(format!("$[{}]", section.name), section.line, "Unknown section."));
                continue;
            }
            for entry in section.entries.iter().filter(|e| !e.used) {
                self.errors.push(Diagnostic::new(path_for(&section.name, &entry.key), entry.line, "Unknown setting."));
            }
        }
    }

    fn build(&mut self) -> Settings {
        Settings {
            appearance: Appearance {
                draw_wallpaper: self.value("Appearance", "drawWallpaper", false, boolean),
                text_scale: self.value("Appearance", "textScale", 1.0, real(0.8, 1.5)),
                launcher_transition_speed: self.value("Appearance", "launcherTransitionSpeed", 1.0, real(0.0, 3.0)),
                control_effects_speed: self.value("Appearance", "controlEffectsSpeed", 1.0, real(0.0, 3.0)),
                wallpaper_transition_speed: self.value("Appearance", "wallpaperTransitionSpeed", 1.0, real(0.0, 3.0)),
                shuffle_at_launch: self.value("Appearance", "shuffleAtLaunch", Shuffle::Off, Shuffle::read),
            },
            bar: Bar {
                position: self.value("Bar", "position", BarPosition::Top, BarPosition::read),
                height: self.value("Bar", "height", 40, integer(24, 64)),
                width: self.value("Bar", "width", 100, integer(20, 100)),
                margin: self.value("Bar", "margin", 0, integer(0, 64)),
                gap: self.value("Bar", "gap", 0, integer(0, 64)),
                outline: self.value("Bar", "outline", BarOutline::Edges, BarOutline::read),
            },
            audio: Audio {
                scroll_step: self.value("Audio", "scrollStep", 5, integer(1, 100)),
                quick_switch: self.list("Audio.QuickSwitch"),
                input_quick_switch: self.list("Audio.InputQuickSwitch"),
                device_names: self.map("Audio.DeviceNames"),
                input_device_names: self.map("Audio.InputDeviceNames"),
            },
            launcher: Launcher {
                width: self.value("Launcher", "width", 540, integer(280, 1200)),
                visible_rows: self.value("Launcher", "visibleRows", 5, integer(1, 20)),
                search_url: self.value("Launcher", "searchUrl", "https://duckduckgo.com/?q={query}".to_string(), query_url),
                bangs: self.pairs("Launcher.Bangs", |key, url| {
                    let name_ok = key.len() <= 32
                        && key.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                        && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                    let mut wrong = Vec::new();
                    if !name_ok {
                        wrong.push("Bang names must use lowercase letters, digits, or hyphens.");
                    }
                    if !is_query_url(url) {
                        wrong.push("Bang URLs must use HTTPS and contain exactly one {query} placeholder.");
                    }
                    wrong
                }),
            },
            clock: Clock { calendar_url: self.text("Clock", "calendarUrl", "") },
            weather: Weather { enabled: self.value("Weather", "enabled", false, boolean), location: self.text("Weather", "location", "") },
            notifications: Notifications {
                max_visible: self.value("Notifications", "maxVisible", 3, |t, f| if t == "-1" { Ok(-1) } else { integer(1, 50)(t, f) }),
            },
            power: Power {
                mode: self.value("Power", "mode", PowerMode::Balanced, PowerMode::read),
                saver_on_battery: self.value("Power", "saverOnBattery", true, boolean),
            },
            battery: Battery {
                low_level: self.value("Battery", "lowLevel", 20, integer(5, 50)),
                critical_level: self.value("Battery", "criticalLevel", 10, integer(2, 30)),
            },
            idle: Idle {
                dim_after: self.value("Idle", "dimAfter", 2.0, real(0.0, 240.0)),
                lock_after: self.value("Idle", "lockAfter", 5.0, real(0.0, 240.0)),
                screen_off_after: self.value("Idle", "screenOffAfter", 6.0, real(0.0, 240.0)),
                sleep_after: self.value("Idle", "sleepAfter", 15.0, real(0.0, 240.0)),
            },
            backlight: Backlight {
                device: self.text("Backlight", "device", ""),
                battery_percent: self.value("Backlight", "batteryPercent", 0, integer(0, 100)),
            },
            night_light: NightLight {
                enabled: self.value("NightLight", "enabled", false, boolean),
                temperature: self.value("NightLight", "temperature", 4000, integer(1000, 6500)),
            },
            tools: Tools {
                ocr_languages: self.value(
                    "Tools",
                    "ocrLanguages",
                    "eng".to_string(),
                    languages(|c| c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'), "+"),
                ),
                dictation_languages: self.value(
                    "Tools",
                    "dictationLanguages",
                    String::new(),
                    languages(|c| (2..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase()), ","),
                ),
                dictation_vocabulary: self.text("Tools", "dictationVocabulary", ""),
                dictation_model: self.text("Tools", "dictationModel", ""),
                dictation_idle_minutes: self.value("Tools", "dictationIdleMinutes", 5, integer(0, 1440)),
            },
        }
    }
}

impl Default for Settings {
    /// Every setting at its default, for before config.ini reads valid.
    fn default() -> Settings {
        Builder { doc: Ini::read(""), errors: Vec::new() }.build()
    }
}

/// The settings in `text`, or every problem in it, by line.
pub(super) fn parse(text: &str) -> Result<Settings, Vec<Diagnostic>> {
    if trim(text).is_empty() {
        return Err(vec![Diagnostic::new("$", 1, "The configuration file is empty.")]);
    }
    let mut doc = Ini::read(text);
    let errors = std::mem::take(&mut doc.errors);
    let mut builder = Builder { doc, errors };
    let settings = builder.build();
    builder.unknown();
    let mut errors = builder.errors;
    if errors.is_empty() {
        return Ok(settings);
    }
    errors.sort_by_key(|e| e.line);
    Err(errors)
}
