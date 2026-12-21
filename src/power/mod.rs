//! Power: the power mode, which sets the system's power profile and how much the theme's
//! effects and the interface move; the session's actions; and Relaunch. The battery, logind,
//! idling and the lid are the files beside it. All of it runs while config.ini is invalid too.

pub mod battery;
mod idle;
pub mod lid;
pub mod session;

use std::cell::RefCell;

use slint::SharedString;

use crate::bar::panels;
use crate::core::{
    bus, command, compositor, ipc, launch,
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

#[derive(Clone, Default, PartialEq, Debug)]
enum Phase {
    #[default]
    Idle,
    Running(&'static str),
    Failed(String),
    Relaunching,
}

#[derive(Default)]
struct Power {
    phase: Phase,
    battery_mode: Option<Mode>,
    saving: bool,
    profiles: Option<bool>,
    profile: Option<&'static str>,
}

thread_local! {
    static POWER: RefCell<Power> = RefCell::default();
}
fn with<T>(f: impl FnOnce(&mut Power) -> T) -> T {
    POWER.with(|p| f(&mut p.borrow_mut()))
}

fn mode() -> Mode {
    with(|p| p.saving.then_some(p.battery_mode)).map_or_else(|| settings::get().power.mode, |picked| picked.unwrap_or(Mode::Saver))
}

/// None while idling has the displays off, as nobody would see the effects.
fn effects_rate() -> Option<u32> {
    match mode() {
        _ if idle::screen_off() => None,
        Mode::Maximum => Some(0),
        Mode::Balanced => Some(if battery::on_battery() { 30 } else { 60 }),
        Mode::Saver => None,
    }
}

fn apply() {
    let saving = battery::on_battery() && settings::get().power.saver_on_battery;
    with(|p| {
        if p.saving != saving {
            (p.saving, p.battery_mode) = (saving, None);
        }
    });
    let rate = effects_rate();
    if crate::themes::fx::host::frame_rate() != rate {
        crate::themes::fx::host::set_frame_rate(rate);
        windows::publish("power.motion", move |w| w.global::<crate::Theme>().set_motion(rate.is_some()));
        windows::redraw_all();
    }
    let mode = mode();
    let profile = with(|p| {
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
    let (saving, profiles, running, error, relaunching) = with(|p| {
        (
            p.saving,
            p.profiles.is_some(),
            SharedString::from(if let Phase::Running(action) = p.phase { action } else { "" }),
            SharedString::from(if let Phase::Failed(error) = &p.phase { error.as_str() } else { "" }),
            p.phase == Phase::Relaunching,
        )
    });
    windows::publish("power", move |w| {
        crate::slint_set!(w.global::<crate::Power>(),
            set_mode => mode, set_saving => saving, set_profiles => profiles, set_running => running.clone(),
            set_error => error.clone(), set_version => env!("SPESHELL_VERSION").into(), set_relaunching => relaunching,
        );
    });
}

fn set_phase(phase: Phase) {
    with(|p| p.phase = phase);
    publish();
}

fn pick(mode: Mode) {
    let saving = with(|p| {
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

fn run(name: &str) -> bool {
    let Some(&(action, failure)) = ACTIONS.iter().find(|(n, _)| *n == name) else { return false };
    if with(|p| matches!(p.phase, Phase::Running(_) | Phase::Relaunching)) {
        return false;
    }
    set_phase(Phase::Idle);
    if action == "lock" {
        crate::lock::lock();
        return true;
    }
    set_phase(Phase::Running(action));
    let _ = slint::spawn_local(async move {
        let done = match action {
            "sleep" => sleep("Suspend").await,
            "hibernate" => sleep("Hibernate").await,
            "restart" => session::manager("Reboot").await,
            "poweroff" => session::manager("PowerOff").await,
            _ => match compositor::end_session().await {
                Some(done) => done,
                None => session::terminate().await,
            },
        };
        set_phase(match done {
            Ok(()) => Phase::Idle,
            Err(e) if e.is_empty() => Phase::Failed(failure.into()),
            Err(e) => Phase::Failed(e),
        });
    });
    true
}

/// Sleeps once the compositor confirmed the session lock, waking turned-off displays first so
/// the lock can draw there. A refused, cancelled or late lock keeps the system awake.
async fn sleep(method: &str) -> Result<(), String> {
    idle::about_to_sleep();
    if let Err(why) = crate::lock::locked_for_sleep().await {
        eprintln!("speshell: {method}: {why}");
        crate::notifications::notice("sleep", "The system stays awake", &why, true, false);
        return Err(why);
    }
    session::manager(method).await
}

async fn find_profiles() {
    let Ok(conn) = bus::system().await else { return };
    let Ok(props) = bus::properties(&conn, PROFILES, PROFILES_PATH, PROFILES).await else { return };
    let (profiles, active): (Vec<bus::Props>, String) =
        (bus::get(&props, "Profiles").unwrap_or_default(), bus::get(&props, "ActiveProfile").unwrap_or_default());
    let performance = profiles.iter().any(|p| bus::get::<String>(p, "Profile").as_deref() == Some("performance"));
    with(|p| (p.profiles, p.profile) = (Some(performance), ["power-saver", "balanced", "performance"].into_iter().find(|n| *n == active)));
    apply();
}

fn relaunch() {
    if with(|p| p.phase == Phase::Relaunching) {
        return;
    }
    set_phase(Phase::Relaunching);
    let in_unit = std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|cg| cg.lines().any(|l| l.ends_with("/speshell.service")));
    let _ = slint::spawn_local(async move {
        if in_unit && command("systemctl").args(["--user", "--no-block", "restart", "speshell.service"]).status().await.is_ok_and(|s| s.success()) {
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
            Ok(()) => drop(slint::quit_event_loop()),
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
            let p = with(|p| format!("phase={:?}, profiles={:?}, version={}", p.phase, p.profiles, env!("SPESHELL_VERSION")));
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
    ipc::register_toggle("awake", idle::keep_awake, |on| {
        idle::set_keep_awake(on);
        Ok(())
    });
    ipc::register("relaunch", "", |_| {
        relaunch();
        "relaunching".into()
    });
    ipc::register("idle", "", |_| idle::describe());
    ipc::register("lid", "", |_| lid::describe());
}

/// For the login: the effects' pace, by the power source and `[Power]`'s defaults, and idling.
pub fn start_login() {
    apply();
    idle::start_login();
    battery::start_login();
    session::start_login();
}

pub fn start() {
    windows::publish("power.actions", |w| {
        crate::slint_set!(w.global::<crate::Power>(),
            on_pick_mode => |i| pick([Mode::Saver, Mode::Balanced, Mode::Maximum][i.clamp(0, 2) as usize]),
            on_toggle_keep_awake => || idle::set_keep_awake(!idle::keep_awake()),
            on_run => |a| { run(&a); },
            on_open_config => || { panels::close(); settings::open_config(); },
            on_relaunch => relaunch,
        );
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
