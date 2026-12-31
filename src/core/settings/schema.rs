//! Strict INI parsing, typed settings and defaults. Themes and icon themes share `Ini`.

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub line: usize,
    pub message: String,
}

impl Diagnostic {
    pub(super) fn new(line: usize, message: impl Into<String>) -> Self {
        Self { line, message: message.into() }
    }

    pub fn text(&self) -> String {
        if self.line > 0 { format!("line {}: {}", self.line, self.message) } else { self.message.clone() }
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
            fn read<T>(text: &str, _: &T) -> Result<Self, String> {
                Self::parse(text).ok_or_else(|| format!("Expected one of: {}.", Self::ALL.iter().map(|v| v.name()).collect::<Vec<_>>().join(", ")))
            }
        }
    };
}

choice!(ThemeMode { Auto = "auto", Light = "light", Dark = "dark" });
choice!(Shuffle { Off = "off", Wallpaper = "wallpaper", Theme = "theme", Both = "both" });
choice!(BarPosition { Top = "top", Bottom = "bottom" });
choice!(BarOutline { Edges = "edges", Full = "full" });
choice!(BarWidget {
    Launcher = "launcher",
    Workspaces = "workspaces",
    Media = "media",
    Clock = "clock",
    Weather = "weather",
    Activity = "activity",
    Tray = "tray",
    Keyboard = "keyboard",
    Audio = "audio",
    Microphone = "microphone",
    Display = "display",
    Network = "network",
    Bluetooth = "bluetooth",
    Notifications = "notifications",
    Awake = "awake",
    Battery = "battery",
    Power = "power",
});
choice!(PowerMode { Maximum = "maximum", Balanced = "balanced", Saver = "saver" });

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DictationModel {
    Gemini,
    TinyAsr,
}

impl DictationModel {
    fn read(text: &str, _: &Option<Self>) -> Result<Option<Self>, String> {
        match text {
            "" => Ok(None),
            "gemini" => Ok(Some(Self::Gemini)),
            // Parakeet was the one on this computer before.
            "tinyasr" | "parakeet" => Ok(Some(Self::TinyAsr)),
            _ => Err("Expected gemini, tinyasr or nothing.".into()),
        }
    }
}

/// The groups of widgets at one part of the bar.
pub type BarGroups = Vec<Vec<BarWidget>>;

#[derive(Clone, Debug, PartialEq)]
pub struct BarWidgets {
    pub left: BarGroups,
    pub center: BarGroups,
    pub right: BarGroups,
}

macro_rules! settings_schema {
    ($(
        $field:ident : $Struct:ident ($section:literal) {
            $($body:tt)*
        }
    ),+ $(,)?) => {
        $(settings_schema!(@struct $Struct {} $($body)*);)+

        #[derive(Clone, Debug, PartialEq)]
        pub struct Settings { $(pub $field: $Struct,)+ }

        impl Builder {
            fn build(&mut self) -> Settings {
                Settings { $($field: settings_schema!(@build self, $Struct, $section, {} $($body)*),)+ }
            }
        }
    };

    (@struct $Struct:ident { $($acc:tt)* }) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $Struct { $($acc)* }
    };
    (@struct $Struct:ident { $($acc:tt)* } $name:ident : $ty:ty => $key:literal, $default:expr, $check:expr; $($rest:tt)*) => {
        settings_schema!(@struct $Struct { $($acc)* pub $name: $ty, } $($rest)*);
    };
    (@struct $Struct:ident { $($acc:tt)* } $name:ident : $ty:ty => $kind:ident($($arg:expr),+); $($rest:tt)*) => {
        settings_schema!(@struct $Struct { $($acc)* pub $name: $ty, } $($rest)*);
    };

    (@build $b:ident, $Struct:ident, $section:literal, { $($acc:tt)* }) => {
        $Struct { $($acc)* }
    };
    (@build $b:ident, $Struct:ident, $section:literal, { $($acc:tt)* } $name:ident : $ty:ty => $key:literal, $default:expr, $check:expr; $($rest:tt)*) => {
        settings_schema!(@build $b, $Struct, $section, { $($acc)* $name: $b.value($section, $key, $default, $check), } $($rest)*)
    };
    (@build $b:ident, $Struct:ident, $section:literal, { $($acc:tt)* } $name:ident : $ty:ty => $kind:ident($($arg:expr),+); $($rest:tt)*) => {
        settings_schema!(@build $b, $Struct, $section, { $($acc)* $name: $b.$kind($($arg),+), } $($rest)*)
    };
}

settings_schema! {
    appearance: Appearance ("Appearance") {
        mode: ThemeMode => "mode", ThemeMode::Auto, ThemeMode::read;
        draw_wallpaper: bool => "drawWallpaper", false, boolean;
        text_scale: f64 => "textScale", 1.0, real(0.8, 1.5);
        launcher_transition_speed: f64 => "launcherTransitionSpeed", 1.0, real(0.0, 3.0);
        control_effects_speed: f64 => "controlEffectsSpeed", 1.0, real(0.0, 3.0);
        wallpaper_transition_speed: f64 => "wallpaperTransitionSpeed", 1.0, real(0.0, 3.0);
        shuffle_at_launch: Shuffle => "shuffleAtLaunch", Shuffle::Off, Shuffle::read;
    },
    bar: Bar ("Bar") {
        enabled: bool => "enabled", true, boolean;
        activity_pill: bool => "activityPill", true, boolean;
        position: BarPosition => "position", BarPosition::Top, BarPosition::read;
        height: i64 => "height", 40, integer(24, 64);
        width: i64 => "width", 100, integer(20, 100);
        margin: i64 => "margin", 0, integer(0, 64);
        gap: i64 => "gap", 0, integer(0, 64);
        outline: BarOutline => "outline", BarOutline::Edges, BarOutline::read;
        spacing: i64 => "spacing", 4, integer(0, 24);
        widgets: BarWidgets => bar_widgets("Bar");
    },
    audio: Audio ("Audio") {
        scroll_step: i64 => "scrollStep", 5, integer(1, 100);
        quick_switch: Vec<String> => list("Audio.QuickSwitch");
        input_quick_switch: Vec<String> => list("Audio.InputQuickSwitch");
        device_names: Vec<(String, String)> => map("Audio.DeviceNames");
        input_device_names: Vec<(String, String)> => map("Audio.InputDeviceNames");
    },
    sounds: Sounds ("Sounds") {
        volume: i64 => "volume", 65, integer(0, 100);
        hello: bool => "hello", true, boolean;
        timer: bool => "timer", true, boolean;
        screenshot: bool => "screenshot", true, boolean;
        critical_battery: bool => "criticalBattery", true, boolean;
    },
    notes: Notes ("Notes") {
        width: i64 => "width", 20, integer(1, 100);
    },
    launcher: Launcher ("Launcher") {
        width: i64 => "width", 640, integer(320, 1200);
        visible_rows: i64 => "visibleRows", 5, integer(1, 20);
        search_url: String => "searchUrl", "https://duckduckgo.com/?q={query}", query_url;
        bangs: Vec<(String, String)> => pairs("Launcher.Bangs", validate_bang);
        commands: Vec<(String, String)> => pairs("Launcher.Commands", validate_command);
    },
    clock: Clock ("Clock") {
        calendar_url: String => "calendarUrl", "", text;
        calendars: Vec<(String, String)> => pairs("Clock.Calendars", validate_calendar);
    },
    weather: Weather ("Weather") {
        enabled: bool => "enabled", false, boolean;
        location: String => "location", "", text;
    },
    notifications: Notifications ("Notifications") {
        max_visible: i64 => "maxVisible", 3, |t, f| if t == "-1" { Ok(-1) } else { integer(1, 50)(t, f) };
    },
    power: Power ("Power") {
        mode: PowerMode => "mode", PowerMode::Balanced, PowerMode::read;
        saver_on_battery: bool => "saverOnBattery", true, boolean;
    },
    battery: Battery ("Battery") {
        low_level: i64 => "lowLevel", 20, integer(5, 50);
        critical_level: i64 => "criticalLevel", 10, integer(2, 30);
    },
    idle: Idle ("Idle") {
        dim_after: f64 => "dimAfter", 2.0, real(0.0, 240.0);
        lock_after: f64 => "lockAfter", 5.0, real(0.0, 240.0);
        screen_off_after: f64 => "screenOffAfter", 6.0, real(0.0, 240.0);
        sleep_after: f64 => "sleepAfter", 15.0, real(0.0, 240.0);
    },
    backlight: Backlight ("Backlight") {
        device: String => "device", "", text;
        battery_percent: i64 => "batteryPercent", 0, integer(0, 100);
    },
    night_light: NightLight ("NightLight") {
        enabled: bool => "enabled", false, boolean;
        temperature: i64 => "temperature", 4000, integer(1000, 6500);
    },
    tools: Tools ("Tools") {
        show_in_recordings: bool => "showInRecordings", false, boolean;
        ocr_languages: String => "ocrLanguages", "eng", tesseract_languages;
        dictation_vocabulary: String => "dictationVocabulary", "", text;
        dictation_model: Option<DictationModel> => "dictationModel", None, DictationModel::read;
        dictation_api_key: String => "dictationApiKey", "", text;
        dictation_language: String => "dictationLanguage", "en", language;
    },
}

fn validate_command(_: &str, command: &str) -> Vec<&'static str> {
    match shlex::split(command) {
        Some(args) if args.first().is_some_and(|s| !s.is_empty() && !s.starts_with('-')) && !command.contains('\0') => vec![],
        _ => vec!["Expected a program name followed by optional arguments with balanced quotes."],
    }
}

fn validate_calendar(_: &str, source: &str) -> Vec<&'static str> {
    if ["https://", "/", "~/"].iter().any(|start| source.starts_with(start)) { vec![] } else { vec!["Expected an https address or the path of a file."] }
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

pub(super) enum Line<'a> {
    Blank,
    Section(Result<&'a str, &'static str>),
    Entry(Result<(&'a str, &'a str), &'static str>),
}

pub(super) fn parse_line(source: &str) -> Line<'_> {
    let line = trim(source);
    if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
        return Line::Blank;
    }
    if line.starts_with('[') {
        let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')).filter(|n| !n.is_empty() && !n.contains(']')).map(trim) else {
            return Line::Section(Err("Malformed section header."));
        };
        return Line::Section(if name.is_empty() { Err("Section names must not be empty.") } else { Ok(name) });
    }
    let Some((key, value)) = source.split_once('=') else {
        return Line::Entry(Err("Expected 'key = value'."));
    };
    let key = trim(key);
    Line::Entry(if key.is_empty() { Err("Property names must not be empty.") } else { Ok((key, trim(value))) })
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
        for (i, source) in text.strip_prefix('\u{feff}').unwrap_or(text).split('\n').enumerate() {
            let source = source.strip_suffix('\r').unwrap_or(source);
            let number = i + 1;
            match parse_line(source) {
                Line::Blank => {}
                Line::Section(Err(msg)) => {
                    doc.errors.push(Diagnostic::new(number, msg));
                    current = Current::None;
                }
                Line::Section(Ok(name)) => {
                    if let Some(first) = doc.sections.iter().find(|s| s.name == name) {
                        doc.errors.push(Diagnostic::new(number, format!("[{name}] is there already, on line {}.", first.line)));
                        current = Current::Skipped;
                    } else {
                        doc.sections.push(Section { name: name.to_string(), line: number, entries: Vec::new(), read: false });
                        current = Current::Section(doc.sections.len() - 1);
                    }
                }
                Line::Entry(entry) => {
                    let section = match current {
                        Current::Skipped => continue,
                        Current::None => {
                            doc.errors.push(Diagnostic::new(number, "Properties must appear inside a section."));
                            continue;
                        }
                        Current::Section(index) => &mut doc.sections[index],
                    };
                    match entry {
                        Err(msg) => doc.errors.push(Diagnostic::new(number, msg)),
                        Ok((key, value)) => {
                            if let Some(first) = section.entries.iter().find(|e| e.key == key) {
                                doc.errors.push(Diagnostic::new(number, format!("'{key}' is set already, on line {}.", first.line)));
                            } else {
                                section.entries.push(Entry { key: key.to_string(), value: value.to_string(), line: number, used: false });
                            }
                        }
                    }
                }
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

fn text(value: &str, _: &String) -> Result<String, String> {
    Ok(value.to_string())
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

fn tesseract_languages(text: &str, fallback: &String) -> Result<String, String> {
    let codes: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == ',' || c == '+').filter(|c| !c.is_empty()).collect();
    if let Some(wrong) = codes.iter().find(|c| !c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
        return Err(format!("'{wrong}' is not a language code."));
    }
    Ok(if codes.is_empty() { fallback.into() } else { codes.join("+") })
}

fn language(text: &str, fallback: &String) -> Result<String, String> {
    let code = text.split(['-', '_']).next().unwrap_or_default();
    match text {
        "" => Ok(fallback.into()),
        _ if (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphabetic()) => Ok(text.into()),
        _ => Err("Expected one language code, such as en or pt.".into()),
    }
}

/// Widgets apart by spaces, their groups by `|`; none may be among those `placed`.
fn bar_groups(text: &str, placed: &[BarWidget]) -> Result<BarGroups, String> {
    let mut placed = placed.to_vec();
    let mut groups = Vec::new();
    for names in text.split('|') {
        let mut group = Vec::new();
        for name in names.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty()) {
            let widget = BarWidget::read(name, &()).map_err(|expected| format!("'{name}' is not a bar widget. {expected}"))?;
            if placed.contains(&widget) {
                return Err(format!("'{name}' is in the bar already."));
            }
            placed.push(widget);
            group.push(widget);
        }
        if !group.is_empty() {
            groups.push(group);
        }
    }
    Ok(groups)
}

/// Settings that are gone, though the files made from an older example have them.
const RETIRED: [&str; 1] = ["dictationIdleMinutes"];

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

    fn value<T>(&mut self, section: &str, key: &str, fallback: impl Into<T>, read: impl Fn(&str, &T) -> Result<T, String>) -> T {
        let fallback = fallback.into();
        let Some(entry) = self.section(section).and_then(|s| s.entries.iter_mut().find(|e| e.key == key)) else { return fallback };
        entry.used = true;
        let line = entry.line;
        match read(&entry.value, &fallback) {
            Ok(v) => v,
            Err(message) => {
                self.errors.push(Diagnostic::new(line, message));
                fallback
            }
        }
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
            errors.extend(wrong.into_iter().map(|m| Diagnostic::new(entry.line, m)));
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

    /// A part the file leaves out has its usual widgets, less those the file puts elsewhere.
    fn bar_widgets(&mut self, section: &str) -> BarWidgets {
        let mut placed = Vec::new();
        let [left, center, right] = ["left", "center", "right"].map(|part| {
            let groups: Option<BarGroups> = self.value(section, part, None, |text, _| bar_groups(text, &placed).map(Some));
            placed.extend(groups.iter().flatten().flatten());
            groups
        });
        let or_usual = |groups: Option<BarGroups>, usual| {
            groups.unwrap_or_else(|| {
                let mut groups = bar_groups(usual, &[]).expect("the usual widgets");
                groups.iter_mut().for_each(|group| group.retain(|widget| !placed.contains(widget)));
                groups.retain(|group| !group.is_empty());
                groups
            })
        };
        BarWidgets {
            left: or_usual(left, "launcher | workspaces"),
            center: or_usual(center, "media clock weather activity"),
            right: or_usual(right, "tray | keyboard audio microphone display | network bluetooth | notifications awake battery power"),
        }
    }

    fn unknown(&mut self) {
        for section in &self.doc.sections {
            if !section.read {
                self.errors.push(Diagnostic::new(section.line, "Unknown section."));
                continue;
            }
            // A key with no value sets nothing, so one an older version left behind is no error.
            for entry in section.entries.iter().filter(|e| !e.used && !e.value.is_empty() && !RETIRED.contains(&e.key.as_str())) {
                self.errors.push(Diagnostic::new(entry.line, "Unknown setting."));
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
        return Err(vec![Diagnostic::new(1, "The configuration file is empty.")]);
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
