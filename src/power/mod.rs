//! Power: the power mode, which sets the system's power profile and how much the theme's
//! effects and the interface move; the session's actions; and Relaunch. The battery, logind,
//! idling and the lid are the files beside it. All of it runs while config.ini is invalid too.

pub mod battery;
pub mod idle;
pub mod lid;
pub mod session;

use std::{cell::RefCell, os::unix::fs::MetadataExt, path::PathBuf};

use crate::PowerState;
use crate::bar::panels;
use crate::core::{
    bus::{self, Follow, Mirror, News, Part},
    command, compositor, ipc, launch,
    settings::{self, PowerMode as Mode},
    watch, windows,
};
use crate::notifications;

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
    /// Whether there is a performance profile; None without power profiles.
    performance: Option<bool>,
    follow: Option<Follow>,
    /// Where Speshell was started from. Once an update replaces that file, the system no longer says.
    exe: PathBuf,
    updated: bool,
}

thread_local! {
    static MIRROR: Mirror = Mirror::new(PROFILES, "");
    static POWER: RefCell<Power> = RefCell::default();
}
fn with<T>(f: impl FnOnce(&mut Power) -> T) -> T {
    POWER.with(|p| f(&mut p.borrow_mut()))
}

/// As the panel lists them.
const MODES: [Mode; 3] = [Mode::Saver, Mode::Balanced, Mode::Maximum];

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
    let performance = with(|p| p.performance).filter(|_| battery::known());
    let profile = performance.map(|performance| match mode() {
        Mode::Saver => "power-saver",
        Mode::Maximum if performance => "performance",
        _ => "balanced",
    });
    let mirror = MIRROR.with(Clone::clone);
    if let Some(profile) = profile
        && mirror.get::<String>(PROFILES_PATH, PROFILES, "ActiveProfile").as_deref() != Some(profile)
    {
        let _ = slint::spawn_local(async move {
            if let Err(e) = mirror.set(PROFILES_PATH, PROFILES, "ActiveProfile", profile).await {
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
    let mode = MODES.iter().position(|m| *m == mode()).unwrap_or(0) as i32;
    let state = with(|p| PowerState {
        mode,
        profiles: p.performance.is_some(),
        saving: p.saving,
        keep_awake: idle::keep_awake(),
        can_hibernate: session::can_hibernate(),
        running: if let Phase::Running(action) = p.phase { action.into() } else { "".into() },
        error: if let Phase::Failed(error) = &p.phase { error.into() } else { "".into() },
        version: env!("SPESHELL_VERSION").into(),
        relaunching: p.phase == Phase::Relaunching,
        updated: p.updated,
    });
    windows::publish("power", move |w| w.global::<crate::Power>().set_state(state.clone()));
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

/// Sets the mode's profile when there are others to pick from, and after the service restarted.
/// One that another program picks stays until the mode changes.
fn profiles_heard(news: News) {
    let profiles = MIRROR.with(|m| m.get::<Vec<bus::Props>>(PROFILES_PATH, PROFILES, "Profiles"));
    let performance = profiles.map(|all| all.iter().any(|p| bus::get::<String>(p, "Profile").as_deref() == Some("performance")));
    let had = with(|p| std::mem::replace(&mut p.performance, performance));
    if had != performance || matches!(news, News::Loaded) {
        apply();
    }
}

/// Says once that an update was installed. The bar's power button keeps a mark until Relaunch.
fn follow_updates() {
    let Ok(exe) = std::env::current_exe() else { return };
    with(|p| p.exe = exe.clone());
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else { return };
    watch::file(dir, name.to_os_string(), || {
        let file = |path: PathBuf| path.metadata().map(|m| (m.dev(), m.ino()));
        let updated = matches!((file("/proc/self/exe".into()), file(with(|p| p.exe.clone()))), (Ok(own), Ok(there)) if own != there);
        if with(|p| std::mem::replace(&mut p.updated, updated)) == updated {
            return;
        }
        publish();
        if updated && notifications::shows_toast(false) {
            notifications::toast(
                "Speshell was updated",
                "Relaunch it to use the new version.",
                &[("relaunch", "Relaunch")],
                Some(std::rc::Rc::new(|_| relaunch())),
            );
        }
    });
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
        let exe = with(|p| p.exe.clone());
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

pub const MODE: ipc::Command = ipc::Command::new("mode", "[maximum | balanced | saver]", |args| {
    if !args.is_empty() {
        pick(Mode::parse(args)?);
    }
    Some(describe_mode())
})
.early();
pub const COMMAND: ipc::Command = ipc::Command::new("power", "[panel | status | lock | sleep | hibernate | logout | restart | poweroff]", |args| {
    Some(match args {
        "" | "panel" => {
            panels::toggle_on_focused("power");
            "ok".into()
        }
        "status" => {
            let p = with(|p| format!("phase={:?}, profiles={:?}, version={}", p.phase, p.performance, env!("SPESHELL_VERSION")));
            format!("mode=({}), {p}, logind=({}), idle=({})", describe_mode(), session::describe(), idle::describe())
        }
        name => {
            let name = if name == "reboot" { "restart" } else { name };
            ACTIONS.iter().find(|(n, _)| *n == name)?;
            if run(name) { "ok" } else { "error: another power action is running" }.into()
        }
    })
})
.early();
pub const BATTERY: ipc::Command = ipc::Command::new("battery", "[panel | status]", |args| {
    Some(match args {
        "" | "panel" if battery::available() => {
            panels::toggle_on_focused("battery");
            "ok".into()
        }
        "" | "panel" => "error: no battery here".into(),
        "status" => battery::describe(),
        _ => return None,
    })
})
.early();
pub const AWAKE: ipc::Command = ipc::Command::new("awake", ipc::SWITCH, |args| {
    ipc::switch(args, idle::keep_awake(), |on| {
        idle::set_keep_awake(on);
        Ok(())
    })
})
.public("")
.early();
pub const RELAUNCH: ipc::Command = ipc::Command::new("relaunch", "", |_| {
    relaunch();
    Some("relaunching".into())
})
.public("")
.early();
pub const IDLE: ipc::Command = ipc::Command::new("idle", "", |_| Some(idle::describe())).early();
pub const LID: ipc::Command = ipc::Command::new("lid", "", |_| Some(lid::describe())).early();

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
            on_pick_mode => |i| pick(MODES[i.clamp(0, 2) as usize]),
            on_toggle_keep_awake => || idle::set_keep_awake(!idle::keep_awake()),
            on_run => |a| { run(&a); },
            on_open_config => || { panels::close(); settings::open_config(); },
            on_relaunch => relaunch,
        );
    });
    panels::register("power", |shown| {
        windows::publish("power.shown", move |w| w.global::<crate::Power>().set_power_shown(shown));
    });
    settings::on_change(|_| apply());
    apply();
    battery::start();
    session::start();
    idle::start();
    lid::start();
    follow_updates();
    let follow = MIRROR.with(|m| m.follow(vec![Part::Object(PROFILES_PATH.into(), PROFILES)], profiles_heard));
    with(|p| p.follow = Some(follow));
}
