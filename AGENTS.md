Validation before handing changes back ONLY WHEN NEEDED:

```bash
just lint test
git diff --check
timeout 5s quickshell --no-color -p shell
```

`quickshell --reload` is not available in QuickShell v0.3. Use Relaunch in the Power panel's header, or restart the process.

## Layout

- `shell/` is Speshell, installed as is to `/usr/share/speshell`: the QML Quickshell loads, the scripts it runs, its two commands, its icons, and the themes it ships with their effects and shader sources. `/usr/bin/speshell` and `speshell-greeter` link into it.
- `tests/` holds the QML unit tests and the Python ones for `speshell-system`, both run by `just test`.
- `preview/` renders Speshell offscreen for local work: the scenes behind `just preview`, `check`, `bench`, and `paint`, and the real bar for `just shot`. Nothing in it ships. `preview/README.md` explains the recipes.
- `packaging/` holds the `PKGBUILD` and what it installs outside `/usr/share/speshell`: the desktop entry, Speshell's user unit, and the units that copy a user's theme for the login screen.

## Architecture

Paths below are under `shell/`. Each folder is one part of Speshell and holds all of it: its services, the panel the bar opens for it, its windows, its bar widget, and the scripts it runs.

- `shell.qml` starts strict config loading, binds the theme to the active palette and text scale, creates the services that act on their own (idle, battery, lid), and gates either `Runtime` or `ConfigErrorWindow`. `Daemon` (the notification server and the IPC targets behind the laptop's keys), the lock screen, and the polkit agent sit outside that gate, so they work with an invalid config.
- `core/` starts the shell and holds what every part stands on: `Runtime` and `Daemon`, which compose it; config (`ConfigService`, `Config.js`, and the config-error window); running processes (`Shell.js`, `Watcher`, `QueuedProcess`); `FeatureSupport`; and the compositor's side, `HyprlandService`, `WorkspaceService` (monitors, workspaces, and windows), and `WindowService`, which matches windows and apps hidden in the tray to desktop entries, brings an app forward, starts apps, and opens links and files. Hyprland-only services (`HyprlandService`, `WorkspaceService`, `DisplayService`) gate on `HyprlandService.running`, so everything Hyprland-only degrades on other compositors.
- `speshell` is the CLI over the IPC targets in `core/Runtime.qml` and `core/Daemon.qml`; it runs the shell it sits in, so from a checkout it runs that checkout's.
- `greeter.qml` is the login screen, a second shell in the same tree that `greeter/speshell-greeter` runs for greetd in the Hyprland of `greeter/hyprland.lua`; `greeter/speshell-greeter-theme` is the root helper that copies a user's theme to `/var/lib/speshell`. It reads no config.ini and can't read the user's home.
- `bar/` is the bar on each screen: its buttons, the workspaces, the tray, the activity chips, and the dropdown that hosts one panel at a time. `PanelService` knows the panels, each in the folder of what it shows, and opens them. There is no Settings panel: options live in config.ini, and a panel writes one only where it changes state there (weather location, night light, power mode).
- `launcher/` is the launcher and its search providers.
- `notifications/` is the notification server, its toasts and panel, and the OSD (`OsdService`).
- `lock/` is the lock screen and `Gate`, the view the lock and login screens share, with the polkit prompt, which asks for a password the same way.
- `power/` is power modes, the battery, idle, the lid, sleep and logind (`SessionService`), keep awake, and the Power panel with Relaunch.
- `network/` (Wi-Fi, VPN, Tailscale, rfkill, and Bluetooth), `audio/` (devices and media players), `display/` (monitors, brightness, and night light), `input/` (keyboard layouts and the touchpad), `clock/` (the clock, the calendar, and timers), `weather/`, `notes/`, and `clipboard/` each hold that part.
- `tools/` holds the capture and input tools `ToolsService` runs, the `lib.sh` they share, and dictation (`DictationService`, its card, and `dictation.py`).
- `themes/` holds `ThemeService` and `EffectsService`, the theme gallery and wallpaper windows, and the shipped themes, each a folder with its palette, its painted wallpapers, and its effects; `common/` holds what they share. `themes/README.md` lists them, how to make one, and the effects API. Effect shaders compile with `just shaders`.
- `components/` holds reusable QML UI primitives, and `Theme`, the default palette and the geometry and typography tokens.
- `system/` holds `speshell-system`, the command behind `speshell system`: a Python program that reads each module's `.conf` under `~/.config/speshell/system/` (this machine is the one named after its hostname, and its `use` lines bring in the rest), reads pacman through pyalpm, plans and applies packages, services, groups, files, and commands, and edits the modules (`add`, `remove`, `enable`, `disable`, `adopt`, `restore`). It has no window: the launcher's `!apply` and `!update` run it in a terminal. `system/README.md` is the format.
- `icons/` holds the pinned Tabler SVG subset (`tabler/`, with its license) and Speshell's own icons in its style (`speshell/`); `components/Icons.js` names them.

QML imports its modules as `qs.<dir>` (`import qs.network`); Quickshell generates their `qmldir`s, and `just lint` builds the same tree for qmllint, runs shellcheck over the shell scripts, ruff's checks and formatting over the Python (`just format` applies it), and rejects `var` and anonymous `function` in QML and JavaScript. JavaScript libraries are imported by relative path.

Prefer deleting unused QML modules over keeping broad helper surfaces. This repo should stay small and direct.

- A new file goes in the folder of the part of Speshell it serves, beside the service, panel, and scripts it works with; `core/` takes only startup and what most parts stand on, and `components/` only UI that several parts share.
- A service's lifecycle is one `phase` string (and an object for the operation in flight), not a set of booleans; flags the panels read derive from it.
- A script with more than a one-line pipe goes in a `.sh` beside the service that runs it (`Shell.script("network/vpn.sh")`), never in a QML string, so shellcheck sees it.
- Settings come from `ConfigService.settings`, shaped as config.ini's sections (`settings.bar.height`) and never null; each service reads its own. A new key goes in `Config.js`'s `build()` with its default, and nowhere else.
- Write text as `Label` with a `role` (body, title, caption, section, heading, display) rather than a bare `Text`; override size, weight, or color only when it means something. Times and lengths go through `components/Format.js`.
- Reuse the shared pieces: `Field` for text input, `ActionTile` for a toned tile that runs something, `DeviceRow` for a device or connection, `IconDisc` for a row's icon, `HeaderButton` for icon actions in a panel's header, `Tab`, `EmptyState`, `SettingRow` with `SegmentedControl`, `SelectMenu`, or `ToggleSwitch`, `LevelRow` for a level with a slider, `Notice` for a warning or a change to keep or undo, `ProgressBar`, `Pill` for a count or badge, `Dialog` for a centered prompt, and `ModalWindow` for a full-screen window that takes the keyboard. Small popups use `Theme.popupFill`/`popupBorder`.
- Whether a command is installed is `FeatureSupport.hasCommand()`; add what a service needs to `wantedCommands`.
- Check UI changes with `just shot <theme> [panels…]`, which renders the real bar offscreen.
- Style through `Theme` tokens: spacing, control heights, icon sizes, radii, and interaction states (`controlFill`, `selectedFill`, `tint*`, `disabledOpacity`, `Theme.alpha()`). Add a token only when several components share the value.
- Laptop hardware goes through its own services: `BatteryService` (charge, warnings, health), `IdleService`, `SessionService` (logind's lid, sleep, locked hint, and hibernate), `LidService` (the laptop's display off while the lid is closed), `BrightnessService` (backlight and keyboard), `RadioService` (rfkill), and `InputService` (touchpad). Each gates on the hardware being there, so a desktop shows none of it. Changes from outside Speshell's panels go to `OsdService`.
- Apps the user opens (desktop entries, links, terminals) start through `WindowService.launch()`, `WindowService.open()`, or `Shell.appCommand()`, each in a systemd scope of its own. Run as Speshell's child, an app would land in `speshell.service`.
- When UI changes system state, call a small domain service (for example `AudioService.stepOutputVolume()` or `BrightnessService.setPercent()`) instead of running processes or writing backend objects from panels.

## Packaging Notes

`packaging/PKGBUILD` uses the Git repository source, so plain `makepkg -si` in `packaging/` is for normal package installs. `.github/workflows/aur.yml` publishes it to the AUR as `speshell-git` whenever it changes on `main`, stamping `pkgver` with the commit's. Use `just local-package-install` when pacman must install a package built from the dirty checkout. It does not restart Speshell; a running one keeps the shaders it already loaded until restarted.

The package owns `/usr/share/speshell`, installed from `shell/`, and the `/usr/bin/speshell` and `speshell-greeter` links into it. User config and data live under:

- `~/.config/speshell/config.ini`
- `~/.local/share/speshell`

Package upgrades and removal should not overwrite those user files.
