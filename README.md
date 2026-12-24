# Speshell

Speshell (pronounced *special*) is my Wayland desktop shell. The bar, launcher,
notifications, lock screen and services run in one Rust process. Slint and the
animated themes share an OpenGL context. A separate CLI manages my Arch machines.

![Fire with the clock panel open](.github/screenshots/fire.jpg)

[Gallery](.github/screenshots/README.md) · [Configuration](shell/config.example.ini) · [Dictation](#dictation) · [Themes](#themes) · [System manager](#system-manager) · [Benchmarks](benchmarks/README.md) · [Development](#development)

## Install on Arch Linux

```sh
paru -S speshell-bin
speshell
```

The x86_64 package includes `speshell-system-bin` as a dependency. Both follow
`main` through [GitHub Releases](https://github.com/vcoscrato/speshell/releases).
After upgrading, run `speshell relaunch` to load the new binary and assets.

### Start with Hyprland

Speshell needs a Wayland compositor with layer-shell. Hyprland adds the
workspaces, window switching, display arrangement, keyboard layouts and
turning the displays off on idle. Add this to `hyprland.lua` for startup,
crash recovery and shortcuts.

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd --all && systemctl --user start hyprland-session.target; "
        .. "systemctl --user start speshell.service || speshell --no-duplicate --daemonize")
end)

hl.config({ misc = { allow_session_lock_restore = true } })
hl.bind("SUPER + SPACE", hl.dsp.exec_cmd("speshell launcher toggle"))
hl.bind("SUPER + N", hl.dsp.exec_cmd("speshell notes toggle"))
hl.bind("SUPER + L", hl.dsp.exec_cmd("speshell lock"))
hl.bind("SUPER + D", hl.dsp.exec_cmd("speshell tool dictate"))
hl.device({ name = "hl-virtual-keyboard-wtype", keybinds = false, share_states = 0 })
```

The user service needs `graphical-session.target`, `WAYLAND_DISPLAY` and
`XDG_SESSION_ID`. The fallback starts an unsupervised shell. Lock restore
allows a restarted shell to resume a locked session.

`speshell lock` asks the compositor for a session lock and returns at once.
It fails when the compositor has no session lock. `speshell msg lock get`
answers `locked` only once the compositor confirms the lock, and
`speshell msg lock status` adds the phase, retries and any sleep it holds.
Suspend and hibernate from Speshell wait for that confirmation and keep the
system awake if it fails. For a sleep logind starts, Speshell delays it up to
logind's inhibitor limit and reports a lock that is still unconfirmed then.

Speshell supplies the notification server, polkit agent and locker. Disable
duplicates. If another tool handles idle time, set the `[Idle]` steps to zero.
Night light needs exclusive control of gamma.

<details>
<summary>Optional greetd login screen</summary>

Install `greetd` and a compositor to host the login screen, Hyprland or Sway.
Name the host in `/etc/greetd/config.toml`.

```toml
[default_session]
command = "speshell-greeter --host hyprland"
user = "greeter"
```

For Sway, use `command = "speshell-greeter --host sway"`. The launcher never
switches hosts: an unknown or missing one stops it with an error
in the journal. The host runs only the login screen and exits with it, and the
session you select starts after that. Both hosts use the system keyboard from
`localectl set-x11-keymap` and the locale from `/etc/locale.conf`. Overrides
in `/etc/speshell/greeter.lua` for Hyprland or `/etc/speshell/greeter.sway`
for Sway come after them.

On battery, the login screen turns the displays off after 2 minutes without
input, on Hyprland, and sleeps after 10.

To host the login screen in another compositor, run `speshell --greeter` as
its only client, as the `greeter` user with greetd's `GREETD_SOCK`, and exit
the compositor when it ends. The compositor needs layer shell. Set
`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME`
under `/var/lib/speshell/greeter`, as `speshell-greeter` does.

Enable `greetd` in place of your display manager. Enable and start
`speshell-greeter-theme@$USER.path` to copy your wallpaper and palette to
`/var/lib/speshell/theme`. For startup logs, use
`journalctl -t speshell-greeter -t speshell-session`.

</details>

## Everyday use

- The launcher opens with frequently used apps. Start typing to search across
  apps, open windows, tools, themes, notes by title, panels and commands.
  Try `volume` or `calendar` to open a panel at its bar button. Panels opened
  by command use the same position on the focused screen.
- Click a section or press Tab, move with the arrow keys and press Enter.
  Searches now stay in that section. Esc, the All button or Backspace with an
  empty query returns to the main search. If a section has no matches, press
  Ctrl+Enter or click Search everywhere to keep the query and search all sections.
- Press Super+N with the binding above to write in [Notes](#notes). The drawer
  opens on the right of the focused screen, over your apps.
- Clipboard keeps your last 100 copies, newest first, with every format the
  app offered, so pasting an old copy brings back its formatting, files or
  picture. Type to search what you copied. Enter pastes into the window you
  came from (install `wtype`), Tab and Enter only copies, and Shift+Delete
  forgets an entry. The trash button or Ctrl+Shift+Delete, pressed twice, clears
  the whole history. Bind `speshell clipboard toggle` to open it directly.
  When the app you copied from quits, your last copy stays on the clipboard.
  History lives in memory under `$XDG_RUNTIME_DIR` and is gone after a
  reboot. Copies marked secret by password managers are never kept.
- From the main search, calculate with `= sqrt(144)`, browse shortcuts with `!`
  or search the web with `? query`.
- Commands lists Apply system, Update system and any terminal programs you add
  under `[Launcher.Commands]` in `config.ini`. For example, `Watch logs = journalctl --user -f`
  adds a searchable entry. Quote arguments that contain spaces. Speshell runs
  the program directly without shell expansion or substitution of search text.
- Open Tools or type `!tools` to browse installed tools. Try `screen`, `ocr`,
  `timer` or `dictate`. Use ↑ and ↓ to choose an action, Tab to switch
  between area and whole screen, and Enter to run it.
- Click the cover in the bar to open Now Playing. Right-click it to play or pause.
- Hover over the weather in the bar for wind and humidity. Click for the
  next hours and days, and All week to compare a week of highs and lows.
- Click the count on a group of repeated notifications to see each message
  and dismiss them individually. Critical alerts always appear separately.
- While you share your screen with an app, a chip beside the clock shows it.
  Hover over it to see which app.
- Run `speshell panel list` and `speshell panel toggle clock`. Scroll over
  the speaker or display button to change volume or brightness.
- Use `speshell help` for commands and `speshell msg` for live IPC verbs.

Edit `~/.config/speshell/config.ini` after first launch. Changes apply on save.
Invalid edits keep the last valid settings. `textScale` in `[Appearance]` makes
all of Speshell's text smaller or larger, from 0.8 to 1.5. With weather enabled, a blank
location uses [ipinfo.io](https://ipinfo.io/) to estimate your location.
Forecasts come from [Open-Meteo](https://open-meteo.com/).

The Network panel lists NetworkManager VPN and WireGuard profiles.
OpenConnect logins require `openconnect`. Install `libsecret` and a Secret
Service keyring to remember credentials. Browser-based VPN logins need
an external client.

<details>
<summary>Optional tools and their Arch packages</summary>

The launcher shows each tool when its dependencies are installed.

| Command | Packages |
| --- | --- |
| `speshell tool screenshot` | `grim slurp` and optionally `swappy` for annotations |
| `speshell tool ocr` | `grim slurp tesseract` and language data such as `tesseract-data-eng` |
| `speshell tool qr` | `grim slurp zbar` |
| `speshell tool record` | `wf-recorder slurp` |
| `speshell tool color` | `hyprpicker` |

</details>

### Calendar

The clock panel lists what's on each day, from calendars you add by a name of
yours to `config.ini`:

```ini
[Clock.Calendars]
Work = https://calendar.google.com/calendar/ical/…/basic.ics
Home = ~/Documents/home.ics
```

In Google Calendar, copy the "Secret address in iCal format" from the calendar's
settings, under Integrate calendar. Outlook, Nextcloud and Fastmail have
iCalendar links too. Speshell only reads them. Whoever has a secret address can
read that calendar, so keep it like a password.

Click a day to see its events, or press Tab until the month is outlined and use the
arrow keys. Join opens an event's Google Meet, Zoom, Teams, Jitsi, Whereby or Webex
call. Ten minutes before an event, a chip beside the clock shows it, and a click
joins its call. Invitations you declined stay out, if the calendar is in Google.

Calendars are read again when you open the panel and shortly before an event could
begin, but not while the screen is locked or off. The last copies stay in
`~/.local/share/speshell/calendars`, for when you are offline.

### Notes

`speshell notes toggle` reopens the last note. Each note remembers whether
you left it in edit or preview mode, even after a restart. New notes open
in edit mode. Press Enter in preview to start editing. You can also use
`speshell notes open`, `speshell notes close` or `speshell notes new`. The
drawer takes 20% of the screen by default. Set `width` in `[Notes]` to change
the percentage. It keeps at least 320 logical pixels when space permits and
leaves tiled windows in place.

| Shortcut | Action |
| --- | --- |
| Tab / Shift+Tab | Next / previous note |
| Ctrl+1 through Ctrl+9 | Jump to a tab |
| Ctrl+P | Filter titles, then use ↑ or ↓ and Enter |
| Ctrl+N / F2 | Create a note / rename the current note |
| Ctrl+F | Find text, then Enter or Shift+Enter for the next or previous match |
| Ctrl+E | Toggle Markdown preview |
| Ctrl+. | Open note actions, including Delete |
| Ctrl+Tab | Insert four spaces |
| Ctrl+C / Ctrl+Shift+C | Copy the selection / copy the entire note and close |
| Esc | Dismiss a search, rename or menu, otherwise close the drawer |
| Ctrl+W | Close the drawer |

Notes autosave to `~/.local/share/speshell/notes/*.txt` or
`$XDG_DATA_HOME/speshell/notes`. Each tab remembers your cursor and scroll
position for the session. Use the **…** menu to delete a note. For five seconds you
can click Undo or press Ctrl+Z before typing again.

## Dictation

Run `speshell tool dictate` or press the shortcut once to record, again to
review and once more to type. Your words appear in the dictation card as you
speak. Fix them there, then type them into the focused field in one step.
Speshell writes into apps as the input method, so
the field must support Wayland's text input: GTK, Qt, Firefox, Zed and most
terminals do. Chromium-based browsers and Electron apps need
`--enable-wayland-ime --wayland-text-input-version=3`. Text with line breaks
is pasted instead, as some apps drop an input method's line breaks, and your
last copy then returns to the clipboard. Make sure `pw-record` is available,
and `wtype` for the pasting.

| Engine | Runs | `[Tools]` settings |
| --- | --- | --- |
| Gemini Transcribe Live | Google's servers | `dictationApiKey` from [AI Studio](https://aistudio.google.com/apikey) |
| Parakeet TDT v3 | locally, with `onnxruntime-cpu` | none, or `dictationModel = parakeet` with a key set |

Gemini streams your audio while you dictate and sends the words back as you
say them, cleaned of filler words and false starts once you pause. It also
follows spoken edits such as "make that a list" or "delete the last sentence".
Its free tier is enough for one person, but Google may use free-tier audio and
text to improve its products; a key from a project with billing avoids that.

An empty model setting picks Gemini when a key is set and Parakeet (670 MB on
first use) otherwise. Both detect the language. Use `dictationVocabulary` for
names and uncommon words. Parakeet unloads after `dictationIdleMinutes` of
inactivity.

## Themes

Open Themes in the launcher or run `speshell theme open`. You can also type
`!theme` or filter by name with `!theme fire`. A theme found from the main
search opens here first. Use ↑ and ↓ to preview and Enter to apply. Each theme remembers its last wallpaper.

Most themes have a light and a dark version, each with its own wallpaper, and
follow the day: light from sunrise to sunset, dark at night. Switch by hand
from the Displays panel or with `speshell theme light` or `dark`. That lasts
until the sun next rises or sets, or until `speshell theme auto`. Set `mode`
in `[Appearance]` to keep one version. The sun's times are those of the
weather's location, or of your time zone's city without it. Cosmos is always
dark, and Relâmpago has one version.

With `drawWallpaper = true`, Wallpapers appears when the active theme has
multiple images. Open it directly with `speshell wallpaper open` or filter by
name with `!wallpaper snow`. To choose a wallpaper for another theme, highlight
that theme and press Tab then Enter. Enter applies both together. Esc returns
to the previous results without changing your desktop.

Add images to `~/.config/speshell/themes/NAME/`, or to `light/` or `dark/` in it
for one version. Using a built-in name extends its wallpapers. A local
`theme.ini` replaces the shipped palette.

```ini
[Theme]
name = Sunset
description = Dusk over the sea
effects = fire

[Colors]
base = #1d1315
text = #f3e3d3
accent = #f0702f

[Light]
base = #fbeede
text = #3d1c14
accent = #b8401a
```

Use a built-in ID or `none` for effects. See [Cosmos](shell/themes/cosmos/theme.ini)
for palette keys. An omitted accent follows `peach`. `[Light]` makes a light
version. What it leaves out stays as in `[Colors]`, except `highlight`, the
accent for small icons and text on a panel, and `mark`, for signs such as the chance
of rain. Speshell works those two out when they are missing. `font` under
`[Theme]` names an installed font for titles and big numbers. Palette changes update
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

## Development

Build both binaries with `just build`. On Arch, install `base-devel git cargo just libxkbcommon wayland fontconfig`.
The manager links against pacman’s libalpm. Output goes to `target/release/` or
`$CARGO_TARGET_DIR/release/`. Use `just format` and `just lint test` with ShellCheck and Ruff.

`just smoke` runs the desktop checks in Docker and saves logs and screenshots
under `~/.cache/speshell-dev/smoke/`. Run `just smoke /path/to/output bash -i`
for an interactive desktop and start `speshell &` inside it. `just run` previews
on your own display with private config and D-Bus.

`just gate` tests the login and lock screens in the same container, with a
mock greetd, a fake logind and synthetic accounts. It covers the launcher with
stub hosts, the greeter on two outputs, the greeter hosted in Sway, and the
locker. The logs, screenshots and the host's startup times go under
`~/.cache/speshell-dev/gate/gate/`. Hyprland as host needs a real session.

Run `just --set features diagnostics smoke` to exercise the animated effects
in the isolated session. The captures go under `smoke/fx/`. For interactive
checks, start `just --set features diagnostics run`, then point a second
terminal at the development shell's private socket.

```sh
export SPESHELL_SOCKET="${XDG_CACHE_HOME:-$HOME/.cache}/speshell-dev/run/ipc.sock"
speshell msg frames
speshell msg fx-check clock cosmos out=/tmp/speshell-clock
```

`frames` reads and resets per-window draw times. With `fx-check SCENE THEME out=DIR`,
`clock`, `controls` and `picks` use scripted inputs. `launcher` takes
`wall=FILE panel=FILE`, and `wallpaper` takes two equal-sized images with
`outgoing=FILE incoming=FILE`. Both accept `times=0.5,1,2.5` in seconds.
`fx-shaders` and `fx-check paint` are available in every build.

For a built-in theme, list its module in `src/themes/mod.rs`; [AGENTS.md](AGENTS.md#writing-effects)
shows how its effects are written. The lowercase painting shaders in
`src/themes/NAME/shaders/` generate the static wallpapers, and `sky.frag` the skies
behind the clock and the launcher's search. Run `just paint NAME`
and commit the shaders and JPEGs together. The launcher, greeter and software
renderer can then load the same image from `shell/themes/NAME/` without GL.
The shell renders animated effects live.

[Actions](.github/workflows/binary.yml) builds each changed package at its
last relevant Git revision. On `main` it verifies public downloads before
updating the AUR, manager first. Set `AUR_SSH_PRIVATE_KEY` for both packages.
Use **Re-run failed jobs** to retry publication without rebuilding.

`just local-package-install` includes uncommitted changes. For offline builds,
extract a release’s source archive and run
`SPESHELL_DIR=/usr/share/speshell cargo build --profile dist --locked --offline`
inside `source/` with the Arch build dependencies installed.

### Roadmap

Explore sharing desktop settings through machine modules while keeping
hardware, models and power settings specific to each PC.

## License

Copyright © 2026 Victor Coscrato. Speshell is free software under the
[GNU GPL version 3 only](LICENSE), without warranty. The lettering of Relâmpago,
Sugar and Christmas uses fonts under the [SIL Open Font License](src/components/fonts/OFL.txt).
