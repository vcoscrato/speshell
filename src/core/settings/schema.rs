//! Strict INI parsing, typed settings and defaults. Themes and icon themes share `Ini`.

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub path: String,
    pub line: usize,
    pub message: String,
}

impl Diagnostic {
    pub(super) fn new(path: impl Into<String>, line: usize, message: impl Into<String>) -> Self {
        Self { path: path.into(), line, message: message.into() }
    }

    pub fn text(&self) -> String {
        let loc = if self.line > 0 {
            format!("line {}: ", self.line)
        } else if !self.path.is_empty() && self.path != "$" {
            format!("{}: ", self.path)
        } else {
            String::new()
        };
        format!("{loc}{}", self.message)
    }
}

macro_rules! choice {
    ($name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name { $($variant),+ }
        impl $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub fn parse(text: &str) -> Option<Self> { Self::ALL.iter().copied().find(|v| v.name() == text) }
            pub fn name(self) -> &'static str { match self { $(Self::$variant => $text),+ } }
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

macro_rules! settings_schema {
    ($(
        $field:ident : $Struct:ident ($section:literal) {
            $($key_field:ident : $ty:ty => $expr:expr),+ $(,)?
        }
    ),+ $(,)?) => {
        $(
            #[derive(Clone, Debug, PartialEq)]
            pub struct $Struct { $(pub $key_field: $ty,)+ }
        )+

        #[derive(Clone, Debug, PartialEq)]
        pub struct Settings { $(pub $field: $Struct,)+ }

        impl Builder {
            fn build(&mut self) -> Settings {
                Settings {
                    $($field: $Struct {
                        $($key_field: {
                            let s: &str = $section;
                            let b: &mut Builder = self;
                            ($expr)(b, s)
                        },)+
                    },)+
                }
            }
        }
    };
}

settings_schema! {
    appearance: Appearance ("Appearance") {
        draw_wallpaper: bool => |b: &mut Builder, s| b.value(s, "drawWallpaper", false, boolean),
        text_scale: f64 => |b: &mut Builder, s| b.value(s, "textScale", 1.0, real(0.8, 1.5)),
        launcher_transition_speed: f64 => |b: &mut Builder, s| b.value(s, "launcherTransitionSpeed", 1.0, real(0.0, 3.0)),
        control_effects_speed: f64 => |b: &mut Builder, s| b.value(s, "controlEffectsSpeed", 1.0, real(0.0, 3.0)),
        wallpaper_transition_speed: f64 => |b: &mut Builder, s| b.value(s, "wallpaperTransitionSpeed", 1.0, real(0.0, 3.0)),
        shuffle_at_launch: Shuffle => |b: &mut Builder, s| b.value(s, "shuffleAtLaunch", Shuffle::Off, Shuffle::read),
    },
    bar: Bar ("Bar") {
        position: BarPosition => |b: &mut Builder, s| b.value(s, "position", BarPosition::Top, BarPosition::read),
        height: i64 => |b: &mut Builder, s| b.value(s, "height", 40, integer(24, 64)),
        width: i64 => |b: &mut Builder, s| b.value(s, "width", 100, integer(20, 100)),
        margin: i64 => |b: &mut Builder, s| b.value(s, "margin", 0, integer(0, 64)),
        gap: i64 => |b: &mut Builder, s| b.value(s, "gap", 0, integer(0, 64)),
        outline: BarOutline => |b: &mut Builder, s| b.value(s, "outline", BarOutline::Edges, BarOutline::read),
    },
    audio: Audio ("Audio") {
        scroll_step: i64 => |b: &mut Builder, s| b.value(s, "scrollStep", 5, integer(1, 100)),
        quick_switch: Vec<String> => |b: &mut Builder, _| b.list("Audio.QuickSwitch"),
        input_quick_switch: Vec<String> => |b: &mut Builder, _| b.list("Audio.InputQuickSwitch"),
        device_names: Vec<(String, String)> => |b: &mut Builder, _| b.map("Audio.DeviceNames"),
        input_device_names: Vec<(String, String)> => |b: &mut Builder, _| b.map("Audio.InputDeviceNames"),
    },
    notes: Notes ("Notes") {
        width: i64 => |b: &mut Builder, s| b.value(s, "width", 20, integer(1, 100)),
    },
    launcher: Launcher ("Launcher") {
        width: i64 => |b: &mut Builder, s| b.value(s, "width", 540, integer(280, 1200)),
        visible_rows: i64 => |b: &mut Builder, s| b.value(s, "visibleRows", 5, integer(1, 20)),
        search_url: String => |b: &mut Builder, s| b.value(s, "searchUrl", "https://duckduckgo.com/?q={query}".into(), query_url),
        bangs: Vec<(String, String)> => |b: &mut Builder, _| b.pairs("Launcher.Bangs", validate_bang),
        commands: Vec<(String, String)> => |b: &mut Builder, _| b.pairs("Launcher.Commands", |_, command| {
            match shlex::split(command) {
                Some(args) if args.first().is_some_and(|s| !s.is_empty() && !s.starts_with('-')) && !command.contains('\0') => vec![],
                _ => vec!["Expected a program name followed by optional arguments with balanced quotes."],
            }
        }),
    },
    clock: Clock ("Clock") {
        calendar_url: String => |b: &mut Builder, s| b.text(s, "calendarUrl", ""),
    },
    weather: Weather ("Weather") {
        enabled: bool => |b: &mut Builder, s| b.value(s, "enabled", false, boolean),
        location: String => |b: &mut Builder, s| b.text(s, "location", ""),
    },
    notifications: Notifications ("Notifications") {
        max_visible: i64 => |b: &mut Builder, s| b.value(s, "maxVisible", 3, |t, f| if t == "-1" { Ok(-1) } else { integer(1, 50)(t, f) }),
    },
    power: Power ("Power") {
        mode: PowerMode => |b: &mut Builder, s| b.value(s, "mode", PowerMode::Balanced, PowerMode::read),
        saver_on_battery: bool => |b: &mut Builder, s| b.value(s, "saverOnBattery", true, boolean),
    },
    battery: Battery ("Battery") {
        low_level: i64 => |b: &mut Builder, s| b.value(s, "lowLevel", 20, integer(5, 50)),
        critical_level: i64 => |b: &mut Builder, s| b.value(s, "criticalLevel", 10, integer(2, 30)),
    },
    idle: Idle ("Idle") {
        dim_after: f64 => |b: &mut Builder, s| b.value(s, "dimAfter", 2.0, real(0.0, 240.0)),
        lock_after: f64 => |b: &mut Builder, s| b.value(s, "lockAfter", 5.0, real(0.0, 240.0)),
        screen_off_after: f64 => |b: &mut Builder, s| b.value(s, "screenOffAfter", 6.0, real(0.0, 240.0)),
        sleep_after: f64 => |b: &mut Builder, s| b.value(s, "sleepAfter", 15.0, real(0.0, 240.0)),
    },
    backlight: Backlight ("Backlight") {
        device: String => |b: &mut Builder, s| b.text(s, "device", ""),
        battery_percent: i64 => |b: &mut Builder, s| b.value(s, "batteryPercent", 0, integer(0, 100)),
    },
    night_light: NightLight ("NightLight") {
        enabled: bool => |b: &mut Builder, s| b.value(s, "enabled", false, boolean),
        temperature: i64 => |b: &mut Builder, s| b.value(s, "temperature", 4000, integer(1000, 6500)),
    },
    tools: Tools ("Tools") {
        ocr_languages: String => |b: &mut Builder, s| b.value(s, "ocrLanguages", "eng".into(), languages(|c| c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'), "+")),
        dictation_languages: String => |b: &mut Builder, s| b.value(s, "dictationLanguages", String::new(), languages(|c| (2..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase()), ",")),
        dictation_vocabulary: String => |b: &mut Builder, s| b.text(s, "dictationVocabulary", ""),
        dictation_model: String => |b: &mut Builder, s| b.text(s, "dictationModel", ""),
        dictation_api_key: String => |b: &mut Builder, s| b.text(s, "dictationApiKey", ""),
        dictation_idle_minutes: i64 => |b: &mut Builder, s| b.value(s, "dictationIdleMinutes", 5, integer(0, 1440)),
    },
}

fn validate_bang(key: &str, url: &str) -> Vec<&'static str> {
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
}

// ── Parsing ──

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
        enum Current {
            None,
            Section(usize),
            Skipped,
        }
        let mut current = Current::None;
        let push_err = |errors: &mut Vec<Diagnostic>, number, msg: String| errors.push(Diagnostic::new("$", number, msg));
        for (i, source) in text.strip_prefix('\u{feff}').unwrap_or(text).split('\n').enumerate() {
            let source = source.strip_suffix('\r').unwrap_or(source);
            let (line, number) = (trim(source), i + 1);
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                let inner = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|n| !n.is_empty() && !n.contains(']'));
                let Some(name) = inner.map(trim) else {
                    push_err(&mut doc.errors, number, "Malformed section header.".into());
                    current = Current::None;
                    continue;
                };
                if name.is_empty() {
                    push_err(&mut doc.errors, number, "Section names must not be empty.".into());
                    current = Current::None;
                } else if let Some(first) = doc.sections.iter().find(|s| s.name == name) {
                    push_err(&mut doc.errors, number, format!("[{name}] is there already, on line {}.", first.line));
                    current = Current::Skipped;
                } else {
                    doc.sections.push(Section { name: name.to_string(), line: number, entries: Vec::new(), read: false });
                    current = Current::Section(doc.sections.len() - 1);
                }
                continue;
            }
            let section = match current {
                Current::Skipped => continue,
                Current::None => {
                    push_err(&mut doc.errors, number, "Properties must appear inside a section.".into());
                    continue;
                }
                Current::Section(index) => &mut doc.sections[index],
            };
            let Some((raw_key, value)) = source.split_once('=') else {
                push_err(&mut doc.errors, number, "Expected 'key = value'.".into());
                continue;
            };
            let key = trim(raw_key);
            if key.is_empty() {
                push_err(&mut doc.errors, number, "Property names must not be empty.".into());
            } else if let Some(first) = section.entries.iter().find(|e| e.key == key) {
                push_err(&mut doc.errors, number, format!("'{key}' is set already, on line {}.", first.line));
            } else {
                section.entries.push(Entry { key: key.to_string(), value: trim(value).to_string(), line: number, used: false });
            }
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

fn is_query_url(text: &str) -> bool {
    text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) && text.matches("{query}").count() == 1
}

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
        in_range(text.parse().map_err(|_| format!("Expected a value from {min} to {max}."))?, min, max)
    }
}

fn real(min: f64, max: f64) -> impl Fn(&str, &f64) -> Result<f64, String> {
    move |text, _| {
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        let ok = match unsigned.split_once('.') {
            Some((whole, fraction)) => digits(fraction) && (whole.is_empty() || digits(whole)),
            None => digits(unsigned),
        };
        if !ok {
            return Err("Expected a number.".into());
        }
        in_range(text.parse().map_err(|_| "Expected a number.")?, min, max)
    }
}

fn query_url(text: &str, _: &String) -> Result<String, String> {
    if is_query_url(text) { Ok(text.to_string()) } else { Err("URL templates must use HTTPS and contain exactly one {query} placeholder.".into()) }
}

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
}

impl Default for Settings {
    fn default() -> Settings {
        Builder { doc: Ini::read(""), errors: Vec::new() }.build()
    }
}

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
