//! A theme greets the session once. The three everyday sounds are the same in every theme.
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use crate::core::{self, compositor, files, paths, settings};
use crate::{lock, notifications, themes};

fn sound(name: &str) -> PathBuf {
    paths::shell_dir().join(format!("sounds/{name}.ogg"))
}

pub fn timer() {
    play(sound("timer"), settings::get().sounds.timer);
}

pub fn screenshot() {
    play(sound("screenshot"), settings::get().sounds.screenshot);
}

pub fn critical_battery() {
    play(sound("battery"), settings::get().sounds.critical_battery);
}

/// Relaunch and crash recovery keep the session. Concurrent logins have separate markers.
fn first_start(dir: &Path, session: &str) -> bool {
    let mut key = DefaultHasher::new();
    session.hash(&mut key);
    files::write_new(&dir.join(format!("hello-{:x}", key.finish())), []).is_ok()
}

pub(super) fn greet() {
    let mut session = compositor::session_id();
    if session.is_empty() {
        session = std::env::var("XDG_SESSION_ID").or_else(|_| std::env::var("WAYLAND_DISPLAY")).unwrap_or_default();
    }
    if session.is_empty() || !first_start(&paths::own_runtime_dir(), &session) || lock::engaged() {
        return;
    }
    let theme = themes::active();
    let user = paths::config_dir().join("themes");
    let built_in = paths::shell_dir().join("themes");
    let file = [user.join(&theme.id), built_in.join(&theme.id)]
        .into_iter()
        .chain(theme.effects.map(|base| built_in.join(base.id())))
        .map(|path| path.join("hello.ogg"))
        .find(|path| path.is_file());
    let Some(file) = file else { return };
    // Let the session settle before opening a stream. Never greet a restored lock screen.
    slint::Timer::single_shot(Duration::from_millis(650), move || {
        if !lock::engaged() {
            play(file, settings::get().sounds.hello);
        }
    });
}

fn play(file: PathBuf, enabled: bool) {
    let volume = settings::get().sounds.volume;
    if !enabled || volume == 0 || settings::phase() != settings::Phase::Valid || notifications::do_not_disturb() || !file.is_file() {
        return;
    }
    // Coalesce a burst of captures or timers, leaving each visual alert intact.
    thread_local! {
        static LAST: RefCell<Option<(PathBuf, Instant)>> = const { RefCell::new(None) };
    }
    if LAST.with_borrow(|last| last.as_ref().is_some_and(|(f, at)| *f == file && at.elapsed() < Duration::from_millis(350))) {
        return;
    }
    LAST.set(Some((file.clone(), Instant::now())));
    let _ = slint::spawn_local(async move {
        let mut player = core::command("pw-play");
        player
            .args(["--media-role", "Notification", "--volume"])
            .arg((volume as f32 / 100.0).to_string())
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // Without an output PipeWire may wait for one indefinitely.
        core::within(Duration::from_secs(3), player.status()).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_belongs_to_the_session() {
        let dir = tempfile::tempdir().unwrap();
        assert!(first_start(dir.path(), "one"));
        assert!(!first_start(dir.path(), "one"));
        assert!(first_start(dir.path(), "two"));
        assert!(!first_start(dir.path(), "one"));
    }
}
