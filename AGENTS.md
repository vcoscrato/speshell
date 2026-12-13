# Speshell

Work on local `explore/*` branches only. Never push or touch `main`. No Claude or
Co-Authored-By trailers. Keep scratch in `~/.cache/speshell-explore`. `/tmp` is RAM.

## Protect the desktop

- Leave the running shell and `/usr/share/speshell` alone. Treat `~/.config/speshell`
  as read-only. No sudo or host installs. Build and install packages in Docker.
- Use the [rig](tests/rig/README.md) with synthetic data for session resources
  (notifications, tray, polkit, lock, idle inhibition), clipboard, outputs and
  hardware actions including Wi-Fi, Bluetooth, sleep and brightness.
- Never scan Wi-Fi, change outputs, touch the clipboard or run grim on the live
  desktop. Never view private snapshots (apps, windows, notifications, networks).
- Brief live previews only. Use `DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null just run`
  with a fresh scratch directory. Follow [isolation rules](docs/development.md#live-previews).
  Never run `msg mode` there. Stop via the private socket or exact PID, never `pkill -f`.

## Design

- Keep Rust and Slint together by feature. Read [development](docs/development.md)
  before changing services. Remove unused code. Avoid helpers without a second user.
- Aim for under 120 MB idle PSS on GL and zero idle CPU. Closed views do no work.
- One job per panel. Show content immediately, reveal actions on hover and keep
  options in `config.ini`. Use Theme tokens and Slint transitions. Preserve each
  theme’s palette, typography, spacing, radii, icons and effects.

## Verify changes

```bash
export CARGO_TARGET_DIR="$HOME/.cache/speshell-explore/target-<task>"
cargo build --release --locked
just lint test
git diff --check
```

Use release builds with no warnings and the repo formatters. Keep test logic out
of production. Inspect UI changes in the rig in at least two themes. For effects,
[compare reference frames](docs/themes.md#verify-effects). After changing a painting,
run `just paint THEME` and commit the shader and JPEG together.
