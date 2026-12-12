//! Power: the power mode, which sets the system's power profile and how much the theme's
//! effects and the interface move; the session's actions; and Relaunch. The battery, logind,
//! idling and the lid are the files beside it. All of it runs while config.ini is invalid too.

pub mod battery;
mod idle;
pub mod lid;
pub mod session;

use std::{cell::RefCell, process::Stdio};

use slint::SharedString;

use crate::bar::panels;
use crate::core::{
    bus, command, hyprland, ipc, launch,
    settings::{self, PowerMode as Mode},
    windows,
};

const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

/// The session's actions, and what each says when it fails without saying why.
const ACTIONS: [(&str, &str); 6] = [
    ("lock", "Could not lock the screen."),
    ("sleep", "Could not suspend the system."),
    ("hibernate", "Could not hibernate the system."),
    ("logout", "Could not log out."),
    ("restart", "Could not restart the system."),
    ("poweroff", "Could not power off the system."),
];

/// Where the session's actions are.
#[derive(Clone, PartialEq, Debug)]
enum Phase {
    Idle,
    Running(&'static str),
    /// The last action failed, as this says.
    Failed(String),
    /// Quitting, for a new shell to start.
    Relaunching,
}

struct Power {
    phase: Phase,
    /// A mode picked while saving on battery, until plugged in.
    battery_mode: Option<Mode>,
    /// Whether the mode last applied was saving on battery: a change forgets `battery_mode`.
    saving: bool,
    /// power-profiles-daemon, once it answers: whether it has a performance profile.
    profiles: Option<bool>,
    /// The profile last asked for.
    profile: Option<&'static str>,
}

thread_local! {
    static POWER: RefCell<Power> = const {
        RefCell::new(Power { phase: Phase::Idle, battery_mode: None, saving: false, profiles: None, profile: None })
    };
}

fn mode() -> Mode {
    match POWER.with(|p| p.borrow().saving.then_some(p.borrow().battery_mode)) {
        Some(picked) => picked.unwrap_or(Mode::Saver),
        None => settings::get().power.mode,
    }
}

/// Frames per second of the theme's effects: 0 ticks with every frame the display shows; None
/// stills them, and the interface's motion with them.
fn effects_rate() -> Option<u32> {
    match mode() {
        Mode::Maximum => Some(0),
        Mode::Balanced => Some(if battery::on_battery() { 30 } else { 60 }),
        Mode::Saver => None,
    }
}

/// Applies the mode to the theme's effects, the interface's motion and the system's power
/// profile. Saving on battery is `[Power] saverOnBattery` on battery; a mode picked then lasts
/// until it stops.
fn apply() {
    let saving = battery::on_battery() && settings::get().power.saver_on_battery;
    POWER.with(|p| {
        let mut p = p.borrow_mut();
        if p.saving != saving {
            p.saving = saving;
            p.battery_mode = None;
        }
    });
    let rate = effects_rate();
    if crate::themes::fx::host::frame_rate() != rate {
        crate::themes::fx::host::set_frame_rate(rate);
        windows::publish("power.motion", move |w| w.global::<crate::Theme>().set_motion(rate.is_some()));
        windows::redraw_all();
    }
    let mode = mode();
    let profile = POWER.with(|p| {
        let mut p = p.borrow_mut();
        // Until UPower says whether it runs on battery, the mode may not be the one to set.
        if !battery::known() {
            return None;
        }
        let profile = match (mode, p.profiles?) {
            (Mode::Saver, _) => "power-saver",
            (Mode::Maximum, true) => "performance",
            _ => "balanced",
        };
        (p.profile.replace(profile) != Some(profile)).then_some(profile)
    });
    if let Some(profile) = profile {
        let _ = slint::spawn_local(async move {
            let set = async { bus::set(&bus::system().await?, PROFILES, PROFILES_PATH, PROFILES, "ActiveProfile", profile).await };
            if let Err(e) = set.await {
                eprintln!("speshell: power profile {profile}: {e}");
            }
        });
    }
    publish();
}

/// Called by the battery when the charger comes or goes.
fn on_battery_changed() {
    apply();
    idle::sync();
    crate::display::backlight::power_source_changed();
}

fn publish() {
    let mode = match mode() {
        Mode::Saver => 0,
        Mode::Balanced => 1,
        Mode::Maximum => 2,
    };
    let (saving, profiles, running, error, relaunching) = POWER.with(|p| {
        let p = p.borrow();
        (
            p.saving,
            p.profiles.is_some(),
            SharedString::from(if let Phase::Running(action) = p.phase { action } else { "" }),
            SharedString::from(if let Phase::Failed(error) = &p.phase { error.as_str() } else { "" }),
            p.phase == Phase::Relaunching,
        )
    });
    windows::publish("power", move |w| {
        let g = w.global::<crate::Power>();
        g.set_mode(mode);
        g.set_saving(saving);
        g.set_profiles(profiles);
        g.set_running(running.clone());
        g.set_error(error.clone());
        g.set_version(env!("SPESHELL_VERSION").into());
        g.set_relaunching(relaunching);
    });
}

fn set_phase(phase: Phase) {
    POWER.with(|p| p.borrow_mut().phase = phase);
    publish();
}

/// Picks a mode: while saving on battery it lasts until plugged in, else it becomes
/// `[Power] mode` in config.ini.
fn pick(mode: Mode) {
    let saving = POWER.with(|p| {
        let mut p = p.borrow_mut();
        if p.saving {
            p.battery_mode = Some(mode);
        }
        p.saving
    });
    if !saving && let Err(e) = settings::set_property("Power", "mode", mode.name()) {
        eprintln!("speshell: [Power] mode: {e}");
    }
    apply();
}

fn describe_mode() -> String {
    let rate = match effects_rate() {
        Some(0) => "effects with every display frame".to_string(),
        Some(fps) => format!("effects at {fps} fps"),
        None => "effects off".to_string(),
    };
    format!("{} on {}: {rate}", mode().name(), if battery::on_battery() { "battery" } else { "AC" })
}

/// Runs a session action: Lock at once; the others as the Power panel's second click, idle
/// sleep or `msg power` ask. Nothing while another runs.
fn run(name: &str) -> bool {
    let Some(&(action, failure)) = ACTIONS.iter().find(|(n, _)| *n == name) else { return false };
    if matches!(POWER.with(|p| p.borrow().phase.clone()), Phase::Running(_) | Phase::Relaunching) {
        return false;
    }
    set_phase(Phase::Idle);
    if action == "lock" {
        crate::lock::lock();
        return true;
    }
    // Under Hyprland without hyprshutdown, Hyprland exits.
    if action == "logout" && hyprland::running() && !launch::has_command("hyprshutdown") {
        hyprland::dispatch_with_fallback("hl.dsp.exit()".into(), "exit".into());
        return true;
    }
    set_phase(Phase::Running(action));
    let _ = slint::spawn_local(async move {
        let done = match action {
            "sleep" => session::manager("Suspend").await,
            "hibernate" => session::manager("Hibernate").await,
            "restart" => session::manager("Reboot").await,
            "poweroff" => session::manager("PowerOff").await,
            // hyprshutdown closes the apps gracefully before Hyprland exits.
            _ if hyprland::running() => hyprshutdown().await,
            _ => session::terminate().await,
        };
        set_phase(match done {
            Ok(()) => Phase::Idle,
            Err(e) if e.is_empty() => Phase::Failed(failure.into()),
            Err(e) => Phase::Failed(e),
        });
    });
    true
}

/// hyprshutdown, to its exit: its error is the first line it says.
async fn hyprshutdown() -> Result<(), String> {
    let out = command("hyprshutdown").stdout(Stdio::null()).output().await.map_err(|_| String::new())?;
    match out.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").trim().to_string()),
    }
}

/// Whether power-profiles-daemon runs and offers performance; the profile it holds now is
/// left alone when it is already the mode's.
async fn find_profiles() {
    let Ok(conn) = bus::system().await else { return };
    let Ok(props) = bus::properties(&conn, PROFILES, PROFILES_PATH, PROFILES).await else { return };
    let profiles: Vec<bus::Props> = bus::get(&props, "Profiles").unwrap_or_default();
    let active: String = bus::get(&props, "ActiveProfile").unwrap_or_default();
    let performance = profiles.iter().any(|p| bus::get::<String>(p, "Profile").as_deref() == Some("performance"));
    POWER.with(|p| {
        let mut p = p.borrow_mut();
        p.profiles = Some(performance);
        p.profile = ["power-saver", "balanced", "performance"].into_iter().find(|name| *name == active);
    });
    apply();
}

/// Starts a new shell once this one has quit: speshell.service restarts it when it runs the
/// shell; else a waiter starts the same binary, with the same arguments and environment.
fn relaunch() {
    if POWER.with(|p| p.borrow().phase == Phase::Relaunching) {
        return;
    }
    set_phase(Phase::Relaunching);
    let in_unit = std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|cg| cg.lines().any(|l| l.ends_with("/speshell.service")));
    let _ = slint::spawn_local(async move {
        // systemd stops this shell and starts the unit again.
        let restarted = in_unit && command("systemctl").args(["--user", "--no-block", "restart", "speshell.service"]).status().await.is_ok_and(|s| s.success());
        if restarted {
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return set_phase(Phase::Failed("Could not relaunch.".into())) };
        let mut waiter = std::process::Command::new("sh");
        waiter
            .args(["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.05; done; exec \"$@\""])
            .arg(std::process::id().to_string())
            .arg(exe)
            .args(std::env::args_os().skip(1));
        if let Some(env) = launch::start_env() {
            waiter.env_clear().envs(env.iter().cloned());
        }
        std::os::unix::process::CommandExt::process_group(&mut waiter, 0);
        match launch::detach(waiter, false) {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => set_phase(Phase::Failed(format!("Could not relaunch: {e}"))),
        }
    });
}

fn register_ipc() {
    ipc::register("mode", "[maximum|balanced|saver]", |args| {
        if !args.is_empty() {
            let Some(mode) = Mode::parse(args) else { return "modes: maximum, balanced, saver".into() };
            pick(mode);
        }
        describe_mode()
    });
    ipc::register("power", "[panel|status|lock|sleep|hibernate|logout|restart|poweroff]", |args| match args {
        "" | "panel" => {
            panels::toggle_on_focused("power");
            "ok".into()
        }
        "status" => {
            let p = POWER.with(|p| format!("phase={:?}, profiles={:?}, version={}", p.borrow().phase, p.borrow().profiles, env!("SPESHELL_VERSION")));
            format!("mode=({}), {p}, logind=({}), idle=({})", describe_mode(), session::describe(), idle::describe())
        }
        name => {
            let name = if name == "reboot" { "restart" } else { name };
            match ACTIONS.iter().any(|(n, _)| *n == name) {
                false => format!("error: unknown power command: {name}"),
                true if run(name) => "ok".into(),
                true => "error: another power action is running".into(),
            }
        }
    });
    ipc::register("battery", "[panel|status]", |args| match args {
        "" | "panel" if battery::available() => {
            panels::toggle_on_focused("battery");
            "ok".into()
        }
        "" | "panel" => "error: no battery here".into(),
        "status" => battery::describe(),
        other => format!("error: unknown battery command: {other}"),
    });
    ipc::register("awake", "[get|on|off|toggle]", |args| {
        match args {
            "" | "get" => {}
            "on" | "off" | "toggle" => idle::set_keep_awake(args == "on" || (args == "toggle" && !idle::keep_awake())),
            other => return format!("error: awake takes on, off or toggle, not {other}"),
        }
        if idle::keep_awake() { "on" } else { "off" }.into()
    });
    ipc::register("relaunch", "", |_| {
        relaunch();
        "relaunching".into()
    });
    ipc::register("idle", "", |_| idle::describe());
    ipc::register("lid", "", |_| lid::describe());
}

/// Starts power: the mode, the battery, logind, idling, the lid, the panels and the commands.
pub fn start() {
    windows::publish("power.actions", |w| {
        let g = w.global::<crate::Power>();
        g.on_pick_mode(|i| pick([Mode::Saver, Mode::Balanced, Mode::Maximum][i.clamp(0, 2) as usize]));
        g.on_toggle_keep_awake(|| idle::set_keep_awake(!idle::keep_awake()));
        g.on_run(|action| {
            run(&action);
        });
        g.on_open_config(|| {
            panels::close();
            settings::open_config();
        });
        g.on_relaunch(relaunch);
    });
    panels::register("power", |shown| {
        windows::publish("power.shown", move |w| w.global::<crate::Power>().set_power_shown(shown));
    });
    register_ipc();
    settings::on_change(|_| apply());
    apply();
    battery::start();
    session::start();
    idle::start();
    lid::start();
    let _ = slint::spawn_local(find_profiles());
}
