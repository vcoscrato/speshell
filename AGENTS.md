# Speshell

Speshell, pronounced *special*, is one Rust binary. The Slint UI and services share an event loop.
The themes' effects draw in the shell's own GL context. The earlier Quickshell implementation
is in Git history.

Validation before handing changes back, only when needed:

```bash
CARGO_TARGET_DIR=~/.cache/speshell-explore/target-<task> just lint test
git diff --check
```

Changes to effects also run the `fx-check` regression (below); changes to the UI are looked at in
the rig, in at least two themes.

## Principles

- **Product quality and a small footprint** are the criteria: idle under about 120 MB PSS on GL,
  zero idle CPU, and closed windows run nothing.
- **Keep the themes recognisable.** The palette, type scale, spacing, radii, icons and effects
  make a theme. The effects keep their `fx-check` references.
- **Speshell's tastes:**
  - Surfaces are calm: no knob-heavy first views, and actions are revealed on hover.
  - Panels are glance surfaces: content at once, no end-of-entrance jump. Each panel has one job.
  - Options live in config.ini, not in panel rows. There is no Settings panel: a panel writes
    config.ini only where it changes state there (weather location, night light, power mode).
  - Everything follows the theme. A hardcoded colour is a bug.
  - No code shaped for tests.
- This repo stays small and direct: delete what nothing uses rather than keep broad helpers.

## Layout

- `src/` is the shell, one folder per part, each holding its Rust and its `.slint`:
  - `main.rs` starts the shell and nothing else. `main.slint` exports the windows for `build.rs`,
    which also embeds the shaders and bakes in the version.
  - `core/` is what every part stands on: settings (config.ini), the config error window, and
    paths; the shared D-Bus connections (`bus.rs`) and following files (`watch.rs`); starting
    apps in their own systemd scope, and `has_command()`; Hyprland; the window registry; the IPC
    behind `speshell msg`, and the `speshell` command (`cli.rs`).
  - `platform/`: the Wayland layer-shell platform, its renderers, and the event loop.
  - `components/`: shared Slint components, the `Theme` and `Icons` globals, and the icon names
    (`icons.rs`).
  - `themes/`: finding and switching themes (`library.rs`), the palette, the gallery, the
    wallpaper, the effects layer (`themes/fx/`, with the GLSL every theme shares in
    `fx/shaders/`), and each theme's effects (`themes/<theme>/`, their shaders and the paintings'
    in `shaders/`).
  - `bar/` also holds the panel host (`panels.rs`), the dropdown every panel shows in.
  - The parts: `bar/`, `launcher/`, `clock/`, `audio/`, `power/`, `network/`, `display/`,
    `notifications/`, `lock/`, `greeter/`, `input/`, `weather/`, `notes/`, `clipboard/`, `tools/`.
- `shell/` holds only what the installed shell reads at run time, and the package copies it as it
  is to `/usr/share/speshell`: each theme's `theme.ini` and wallpapers (`themes/`), the icons
  (`icons/`: the pinned Tabler subset with its license, and Speshell's own), `config.example.ini`,
  `speshell-system` (`system/`), the login screen's files (`greeter/`), and the scripts the parts
  run, each in its part's folder (`core/terminal.sh`, `network/vpn.sh`, `tools/`).
  `core::paths::shell_dir()` finds it: `SPESHELL_DIR`, else the path baked in at build time (the
  package's), else the checkout's `shell/`.
- `tests/`: the Python tests for `speshell-system`, the rig (`tests/rig`), and the laptop check.
- `docs/development.md` covers service and panel integration. `tests/rig/README.md` covers the headless desktop and `just smoke`.
- `packaging/`: the `PKGBUILD` and what it installs outside `/usr/share/speshell`: Speshell's user
  unit and the units that copy a user's theme for the login screen.

A new file goes in the folder of the part it serves, beside the service, panel, and scripts it
works with; `core/` takes only startup and what most parts stand on, and `components/` only UI
that several parts share.

## How a part is built

- **Service.** A Rust module owns the part's state and talks to the system.
  - It runs on the UI thread, async through `slint::spawn_local`: zbus's async API for D-Bus,
    async-io for sockets, `core::command()` (async-process) for processes.
  - Blocking work goes to a thread, which hands its result back with
    `slint::invoke_from_event_loop`.
  - It listens to signals and never polls when a signal exists.
  - A signal that acts (lock, unlock, sleep) counts only from its sender's current unique name.
    Any client on the system bus may send a signal with a service's path and names, even
    straight to the shell past the bus's match rules, and zbus can't check a well-known sender
    itself. `core/bus.rs`'s `Owner` does it; `power/session.rs` uses it.
  - When the UI changes system state, it calls the part's service, never runs processes or
    writes backend objects itself.
- **Lifecycle.** One enum per service (its phase), not a set of booleans. Flags the UI reads derive
  from it.
- **View model.** Each part has one Slint `global` in its `.slint`: properties and models for
  state, callbacks for actions. The service writes the global and answers its callbacks;
  components bind to it.
  - Slint gives every window its own copy of each global. So services publish through the window
    registry (`core/windows.rs`), which applies a part's state to every open window and to
    windows made later.
  - Lists are shared `Rc<VecModel>`s, set once per window and changed in place.
- **UI.** Compose from `components/`:
  - `Label` with a role;
  - inputs and settings: `Field`, `ToggleSwitch`, `SegmentedControl`, `SelectMenu`, `Slider`,
    `SettingRow`;
  - rows and headers: `DeviceRow`, `IconDisc`, `HeaderButton`, `TabBar`, `LevelRow`,
    `PanelHeader`, `SectionHeader`;
  - actions: `ActionTile`, `Button`, `IconButton`;
  - status: `EmptyState`, `Notice`, `ProgressBar`, `Pill`;
  - prompts: `Dialog`.

  Add a shared component when a second part needs it. Style only through `Theme` tokens.
- **Motion.** Use Slint's `animate`, `states` and `transitions` with `Theme` durations. No
  hand-built springs. Theme effects are the one exception.
- **Windows.** Keep them few:
  - a bar per output;
  - one dropdown that hosts one panel at a time;
  - the launcher, toasts and the OSD;
  - lock surfaces and dialogs.

  Each is a Slint `Window` that the platform maps as a layer surface (`LayerSpec`), its namespace
  `speshell-<window>` (`speshell-bar`, `speshell-launcher`, `speshell-panel`, …), which compositor
  rules match.
- **Settings.** `core/settings/schema.rs` reads config.ini into typed sections, with every default in
  one place, `build()`. A new key goes there with its default, and in `shell/config.example.ini`
  with what it does. Unknown keys and bad values open the config error window.
- **Scripts.** A script with more than a one-line pipe goes in a `.sh` in its part's folder under
  `shell/`, never in a Rust string, so shellcheck sees it.
- **Apps the user opens** start in a systemd scope of their own (`core::launch`), never as the
  shell's children, which would land in `speshell.service`.
- **Gating.** Hyprland-only features check that Hyprland is running; hardware features (battery,
  backlight, lid, touchpad, rfkill) check that the hardware is there, so a desktop shows none of
  it. Call `has_command()` before running an optional tool. Changes made outside Speshell's
  panels show on the OSD.
- **IPC.** `speshell msg <part> <verb> …`. Each part registers its own verbs; `speshell COMMAND`
  (`core/cli.rs`) is the user's grammar over them.

See `docs/development.md` for a worked example of publishing state to Slint.

## Rules for working here

- Commit on local `explore/*` branches only. Never push, never touch `main`. No Claude or
  Co-Authored-By lines in commits.
- Don't touch the session's Speshell (the running `speshell` process) or `/usr/share/speshell`.
  `~/.config/speshell/` is read-only.
- **Test in the rig (`tests/rig`), never on the live desktop,** anything that:
  - owns a session-wide resource: the notification server, the tray watcher, the polkit agent,
    session lock, idle inhibition;
  - changes outputs or the clipboard;
  - acts on the system: Wi-Fi, Bluetooth, sleep, brightness.
- **On the live desktop, only brief on-screen runs** (`just run` sets up most of this):
  - run under `dbus-run-session`, so the notification server and the other session-wide names
    never meet the session's Speshell's;
  - with a socket of your own (`SPESHELL_SOCKET`, an absolute path), and a runtime directory of
    your own (`XDG_RUNTIME_DIR`, with `WAYLAND_DISPLAY` the absolute path of the session's), so
    the clipboard history and the tools' files never mix with the session's;
  - never `msg mode NAME` there: on AC it saves the mode to config.ini, as the Power panel does;
  - with the real system bus, the shell offers itself as polkit's agent; polkit refuses while
    the session's agent is up, so point `DBUS_SYSTEM_BUS_ADDRESS` at nothing when the run doesn't
    need the system bus;
  - point `XDG_CONFIG_HOME` at a copy of config.ini without `[NightLight] enabled` (so the run never
    takes the screen's gamma) and `XDG_DATA_HOME` at an empty directory: what the shell writes
    (config.ini, palette.json, which matugen turns into the desktop's app themes, launcher usage,
    notes) then stays in scratch. Never run the palette step, `gsettings` or `matugen` with the
    owner's own config;
  - stop it with `msg quit` or kill the exact PID, never `pkill -f`;
  - never change monitors, never touch the clipboard, no `grim` of the live screen;
  - no Wi-Fi scans: they stall 2.4 GHz input on this machine.
- No `sudo` and nothing installed on the host: packages are built and installed in Docker
  (`tests/rig/rig.sh package` and `install`).
- Don't view snapshots that show private data: the app list, window titles, notifications,
  network names. In the rig, use test data.
- Large scratch goes under `~/.cache/speshell-explore`: `/tmp` is RAM.
- **Build:** `CARGO_TARGET_DIR=~/.cache/speshell-explore/target-<task> cargo build --release`. No
  warnings, and `just lint` clean: `cargo fmt` (`.rustfmt.toml`: 160 columns, small heuristics at
  their widest, so one-line items stay one line), clippy, shellcheck, ruff. No qmlformat-style
  reflowing by hand either: the hand style is the formatter's.
- **Effects:** the `fx-check` scenes in `~/.cache/speshell-explore/ref/commands.txt` and
  `commands-controls.txt` stay byte-identical (`cmp`), unless a change to an effect is
  intended: each line is a name and a `msg` line, run against a shell of its own (the rules
  above, with `__EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/10_nvidia.json`), its
  `out=` pointed at scratch.
- **Paintings:** a theme's wallpapers are painted by shaders (`src/themes/<theme>/shaders/`, named
  in lowercase). After editing one, `just paint <theme>` renders it into
  `shell/themes/<theme>/<painting>.jpg`; commit both in the same change.

## Packaging

`packaging/PKGBUILD` builds from the Git repository, so plain `makepkg -si` in `packaging/` is a
normal package install. `.github/workflows/aur.yml` publishes it to the AUR as `speshell-git`
whenever it changes on `main`, stamping `pkgver` with the commit's. `just local-package-install`
builds and installs a package from the dirty checkout; it doesn't restart Speshell, and the
running one keeps the binary and assets it started with until `speshell relaunch`.

The package owns `/usr/bin/speshell`, `/usr/share/speshell` (installed from `shell/`) and the
`/usr/bin/speshell-greeter` link into it. User config and data live under:

- `~/.config/speshell/config.ini`
- `~/.local/share/speshell`

Package upgrades and removal never touch them. Runtime files are in `$XDG_RUNTIME_DIR/speshell/`
(the IPC socket `ipc.sock` with its log and lock, the clipboard history, the tools' files, the
touchpad's state) and `$XDG_RUNTIME_DIR/speshell-locked`.
