# Speshell

Speshell (pronounced *special*) is my Wayland desktop shell. The bar, launcher,
notifications, lock screen and services run in one Rust process. Slint and the
animated themes share an OpenGL context. A separate CLI manages my Arch machines.

![Fire with the clock panel open](.github/screenshots/fire.jpg)

[Gallery](.github/screenshots/README.md) · [Configuration](shell/config.example.ini) · [Dictation](#dictation) · [Themes](#themes) · [System manager](#system-manager) · [Benchmarks](#benchmarks) · [Development](#development)

## Install on Arch Linux

```sh
paru -S speshell-bin
speshell
```

The x86_64 package includes `speshell-system-bin` as a dependency. Both follow
`main` through [GitHub Releases](https://github.com/vcoscrato/speshell/releases).
After upgrading, run `speshell relaunch` to load the new binary and assets.

Moving from `speshell-git`? Rename it in your machine modules and accept the
package conflict. Config and data under `~/.config/speshell` and
`~/.local/share/speshell` stay in place. Log back in when switching from
[Quickshell](https://github.com/vcoscrato/speshell/tree/quickshell).

### Start with Hyprland

Speshell needs a Wayland compositor with layer-shell. Hyprland also supports
workspace and display controls. Add this to `hyprland.lua` for startup,
crash recovery and shortcuts.

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd --all && systemctl --user start hyprland-session.target; "
        .. "systemctl --user start speshell.service || speshell --no-duplicate --daemonize")
end)

hl.config({ misc = { allow_session_lock_restore = true } })
hl.bind("SUPER + SPACE", hl.dsp.exec_cmd("speshell launcher toggle"))
hl.bind("SUPER + L", hl.dsp.exec_cmd("speshell lock"))
hl.bind("SUPER + D", hl.dsp.exec_cmd("speshell tool dictate"))
hl.device({ name = "hl-virtual-keyboard-wtype", keybinds = false, share_states = 0 })
```

The user service needs `graphical-session.target`, `WAYLAND_DISPLAY` and
`XDG_SESSION_ID`. The fallback starts an unsupervised shell. Lock restore
allows a restarted shell to resume a locked session.

Speshell supplies the notification server, polkit agent and locker. Disable
duplicates. If another tool handles idle time, set the `[Idle]` steps to zero.
Night light needs exclusive control of gamma.

<details>
<summary>Optional greetd login screen</summary>

Set the default session in `/etc/greetd/config.toml`.

```toml
[default_session]
command = "speshell-greeter"
user = "greeter"
```

Enable `greetd` in place of your display manager. Enable and start
`speshell-greeter-theme@$USER.path` to copy your wallpaper and palette to
`/var/lib/speshell/theme`. Add monitor settings to `/etc/speshell/greeter.lua`.

</details>

## Everyday use

- Open the launcher to find apps and windows, calculate `= sqrt(144)` or search with `? query`.
- Run `speshell panel list` and `speshell panel toggle clock`. Scroll over
  the speaker or display button to change volume or brightness.
- Use `speshell help` for commands and `speshell msg` for live IPC verbs.

Edit `~/.config/speshell/config.ini` after first launch. Changes apply on save.
Invalid edits keep the last valid settings. With weather enabled, a blank
location uses [ipinfo.io](https://ipinfo.io/) to estimate your location.
Forecasts come from [Open-Meteo](https://open-meteo.com/).

<details>
<summary>Optional tools and their Arch packages</summary>

The Tools panel shows each action when its dependencies are installed.

| Command | Packages |
| --- | --- |
| `speshell tool screenshot` | `grim slurp wl-clipboard` and optionally `swappy` for annotations |
| `speshell tool ocr` | `grim slurp wl-clipboard tesseract` and language data such as `tesseract-data-eng` |
| `speshell tool qr` | `grim slurp wl-clipboard zbar` |
| `speshell tool record` | `wf-recorder slurp` |
| `speshell tool color` | `hyprpicker wl-clipboard` |

</details>

## Dictation

Run `speshell tool dictate` or press the shortcut once to record, again to
review and once more to type. Both engines transcribe locally. Install
`wtype` and make sure `pw-record` is available.

| Engine | Arch package | `[Tools]` settings |
| --- | --- | --- |
| Parakeet TDT v3 | `onnxruntime-cpu` | `dictationModel = parakeet` and an empty `dictationLanguages` for automatic detection |
| Whisper large-v3-turbo | `whisper-cpp` | `dictationModel = whisper` or a local model path. Optionally limit languages with `dictationLanguages = en, pt` |

An empty model setting prefers Parakeet (670 MB on first use). A language list
or a machine with only `whisper-server` selects Whisper. An explicit model wins.
Use `dictationVocabulary` for names and uncommon words. The model unloads
after `dictationIdleMinutes` of inactivity.

## Themes

Type `!theme` or `!wallpaper` in the launcher. Filter by typing, preview with
the arrows, press Enter to choose or Esc to go back.

Add images to `~/.config/speshell/themes/NAME/`. Using a built-in name extends
its wallpapers. A local `theme.ini` replaces the shipped palette.

```ini
[Theme]
name = Sunset
description = Dusk over the sea
effects = fire

[Colors]
base = #1d1315
text = #f3e3d3
accent = #f0702f
```

Use a built-in ID or `none` for effects. See [Cosmos](shell/themes/cosmos/theme.ini)
for palette keys. An omitted accent follows `peach`. Palette changes update
GTK’s color scheme and `~/.local/share/speshell/palette.json`. With a matugen
config, Speshell also runs `matugen json`. Templates can use Speshell names
(`{{colors.accent.default.hex}}`), Material roles, base16, tints and `{{mode}}`.

## System manager

`speshell-system` is a standalone Arch CLI and Rust library. Install it alone
with `paru -S speshell-system-bin` or build with `cargo build --release --locked -p speshell-system`.
The desktop’s `speshell system` forwards the same arguments.

1. Run `speshell-system init` to capture the current machine.
2. Edit `~/.config/speshell/system/<hostname>.conf`. The hostname match ignores case. Share modules across PCs with `use`.
3. Run `speshell-system` to preview the plan, then `speshell-system apply` to confirm it. The launcher shortcut is `!apply`.
4. Run `speshell-system update` or `!update` to upgrade first. Use `speshell-system help` for all commands.

```text
# laptop.conf
use base hyprland
networkmanager
service NetworkManager
user-service example.timer
group video
linger
file ~/.bashrc
file /etc/keyd/default.conf keyd.conf
on /etc/keyd/*: systemctl reload keyd
run rustup default stable
```

| Declaration | Behavior |
| --- | --- |
| `use MODULE...` | Includes modules recursively. |
| Package name | Installs a repository or AUR package. AUR packages require paru or yay. Installed providers count. List group members individually. |
| `service` / `user-service` | Enables a system or user unit. `%u` expands to your username. |
| `group` / `linger` | Adds group membership at next login or starts user services at boot. |
| `file PATH [NAME] [MODE]` | Reads `files/<module>/NAME`. The default name is the destination basename without the leading dot, such as `files/laptop/bashrc`. Directories expand file by file. |
| `on GLOB: COMMAND` | Runs once after matching files change across included modules. `*` crosses directories. Hooks for `~/` run as you and hooks for `/` run as root. |
| `run COMMAND` | Runs as you once per machine, from the module’s files directory if present. Edits or failures cause another run. Deleting the line cannot undo it. |

An unquoted `#` at the start or after whitespace begins a comment. Review
commands and file changes before applying a module.

**Home files** are symlinks. Conflicts leave unrelated links alone. Use
`speshell-system adopt FILE` to bring your edits into a module or `restore FILE`
to put its link back. Replaced files go to `~/.local/share/speshell/system/replaced/`.

**System files** are copied as root. Default modes are 644, 755 for executables
and 440 under `/etc/sudoers.d`. Sudoers changes must pass `visudo`. Originals
go to `/var/lib/speshell/system/originals/`. Removing a declaration restores
the original or a cached package file, or deletes a file Speshell created.
Unknown history or a missing archive leaves the file in place.

**Applying a plan** installs replacements before removals, places files,
reloads systemd as needed, runs hooks, enables memberships and units, then
runs one-time commands. State lives in `~/.local/share/speshell/system/state.json`.
Only one apply or update runs at once. Unmanaged packages require an explicit
`apply --remove PACKAGE`. Updates ask before removals or demotions. `--yes`
skips the plan prompt. Package managers and sudo can still prompt.

## Benchmarks

`just bench` prints a comparison of this checkout’s release build and the archived
[Quickshell implementation](https://github.com/vcoscrato/speshell/tree/quickshell).
Run it from a full clone with Python 3, Docker and the [build dependencies](#development).
Allow about three minutes after the builds. Plug in the laptop and close busy apps.

Use `just bench desktop` or `just bench laptop` to replace only that machine’s
table below. The Rust revision identifies the last commit that changed the
shell or its build inputs. Each shell gets a fresh, offline Docker session.
The running desktop stays in place.

Each shell runs Cosmos in balanced mode on a 1920 × 1080 Sway display using
Mesa software rendering with four worker threads. Results are medians of three
eight-second samples per scene. PSS includes helpers and apportions shared
memory across processes. CPU uses 100% per logical core. Buffers/s counts
submissions from the busiest surface. Panel list is the median of 25 CLI round
trips after five warmups. GPU performance and battery life require separate
measurements.

### Desktop

<!-- bench:desktop -->
AMD Ryzen 9 7900 12-Core Processor · 2026-12-14 · quickshell 0.3.2-1 · qt6-base 6.12.1-2 · mesa 1:26.3.1-3

| Metric | Quickshell `042a13f` | Rust/Slint `e4039af` |
| --- | ---: | ---: |
| Panel list (ms) | 17.95 | 2.17 |
| Idle PSS (MiB) | 360.4 | 214.1 |
| Idle CPU (%) | 0.1 | 0.0 |
| Clock PSS (MiB) | 375.2 | 225.2 |
| Clock CPU (%) | 64.0 | 46.6 |
| Clock buffers/s | 60.9 | 60.0 |
| Launcher PSS (MiB) | 518.5 | 260.2 |
| Launcher CPU (%) | 227.2 | 248.5 |
| Launcher buffers/s | 57.2 | 61.1 |
<!-- /bench:desktop -->

### Laptop

<!-- bench:laptop -->
Run `just bench laptop` on the laptop to record its first comparison.
<!-- /bench:laptop -->

## Development

Build both binaries with `just build`. On Arch, install `base-devel git cargo just libxkbcommon wayland fontconfig`.
The manager links against pacman’s libalpm. Output goes to `target/release/` or
`$CARGO_TARGET_DIR/release/`. Use `just format` and `just lint test` with ShellCheck and Ruff.

`just smoke` runs the desktop checks in Docker and saves logs and screenshots
under `~/.cache/speshell-dev/smoke/`. Run `just smoke /path/to/output bash -i`
for an interactive desktop and start `speshell &` inside it. `just run` previews
on your own display with private config and D-Bus.

For a built-in theme, register its module in `src/themes/mod.rs` and effects
in `src/themes/fx/theme.rs`. Render lowercase painting shaders with
`just paint NAME`. Commit the shaders and JPEGs together.

[Actions](.github/workflows/binary.yml) builds each changed package at its
last relevant Git revision. On `main` it verifies public downloads before
updating the AUR, manager first. Set `AUR_SSH_PRIVATE_KEY` for both packages.
Use **Re-run failed jobs** to retry publication without rebuilding.

`just local-package-install` includes uncommitted changes. For offline builds,
extract a release’s source archive and run
`SPESHELL_DIR=/usr/share/speshell cargo build --release --locked --offline`
inside `source/` with the Arch build dependencies installed.

### Roadmap

Explore sharing desktop settings through machine modules while keeping
hardware, models and power settings specific to each PC.

## License

Copyright © 2026 Victor Coscrato. Speshell is free software under the
[GNU GPL version 3 only](LICENSE), without warranty. The [Tabler icons](shell/icons/tabler/NOTICE.md)
retain their MIT license.
