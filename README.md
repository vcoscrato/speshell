# Speshell

Speshell (pronounced *special*) is my desktop shell for Arch Linux and Hyprland: a bar, a dashboard, a
launcher, notifications, notes, dictation, and lock and login screens in one program.

Have everything in a bar, in a dashboard a key away, or both:

| Bar | Dashboard |
| --- | --- |
| ![Fire with the clock panel open from the bar](.github/screenshots/fire.jpg) | ![The dashboard in Water by day](.github/screenshots/dashboard.jpg) |

[Try it in your browser](https://speshell.vcoscrato.com) · [Gallery](.github/screenshots/README.md) · [Benchmarks](benchmarks/README.md)

## Install

```sh
paru -S speshell-bin
```

Add this to `hyprland.lua` and log in again:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd --all && systemctl --user start hyprland-session.target; "
        .. "systemctl --user start speshell.service || speshell --no-duplicate --daemonize")
end)

hl.config({ misc = { allow_session_lock_restore = true } })
hl.bind("SUPER + SPACE", hl.dsp.exec_cmd("speshell launcher toggle"))
hl.bind("SUPER + A", hl.dsp.exec_cmd("speshell dashboard"))
hl.bind("SUPER + N", hl.dsp.exec_cmd("speshell notes toggle"))
hl.bind("SUPER + L", hl.dsp.exec_cmd("speshell lock"))
hl.bind("SUPER + D", hl.dsp.exec_cmd("speshell tool dictate"))
```

Turn off any other notification daemon, polkit agent, locker or idle manager. After an update, relaunch
from the Power panel or with `speshell relaunch`. Other compositors with layer-shell work too, without workspaces and window switching.

## Use

The bar and the dashboard share their buttons and panels. Use either, or both.

- **The bar** is always in sight. Click its emblem for the launcher, a workspace to go to it, and a button for its panel.
- **The dashboard** slides in from the left with **Super+A**: the clock, workspaces, tray, buttons, calendar and what's
  playing. Panels open inside it, and Escape or the mouse's Back button goes back. It can also be pinned to a workspace,
  beside its windows.
- In either, scroll on the speaker or the microphone to change its level, and right-click to cycle devices. Right-click
  the keyboard layout to switch to the next one. The bell has a dot when something is new.
- The speaker's panel also has the volume of each app with sound open.
- A USB drive or memory card has an icon in the tray while it is plugged in. Click it to open or eject it.
- **Super+Space** opens the launcher. Type to find anything, down to a line of a note, or what you want done: `mute`,
  `25 min tea`, a speaker to switch to, a meeting to join. `=` calculates, `?` searches the web and `!` lists shortcuts.
- **Super+N** opens your notes, kept as text files in `~/.local/share/speshell/notes`.
- **Super+D** dictates. Press again to review, and again to type it. The launcher finds your last five
  under "dictation" until you log out, even those you discarded.
- **Super+L** locks.
- The clipboard keeps your last 100 copies until you restart. Copies marked secret by password managers are left out.

`speshell help` lists the commands. Some tools need a package:

| Tool | Packages |
| --- | --- |
| Open and eject USB drives | `udisks2` |
| Paste copies and dictations into apps, outside Hyprland | `wtype` |
| Record the screen, or save clips of the last 30 seconds | `gpu-screen-recorder` |
| Copy text from the screen | `tesseract tesseract-data-eng` |

## Settings

Everything is in `~/.config/speshell/config.ini` and applies when you save.
[The example](shell/config.example.ini) explains every setting.

Choose the widgets of the bar and the dashboard, and their groups, by name:

```ini
[Bar]
left = launcher | workspaces
center = media clock weather activity
right = tray | audio network | notifications battery power
```

For the dashboard alone, turn the bar off. During a recording or a shared screen, and when an event is about to begin,
a small pill still says so, unless `activityPill = false`. Drag it where you like, or hide it until that is over.

Speshell stays out of what you record: the pill doesn't show, and a recording pauses while the dashboard, a panel or the
launcher is open. To show Speshell to others, set `showInRecordings = true` under `[Tools]`.

```ini
[Bar]
enabled = false
```

To see your calendars, add their iCal links. In Google Calendar, that is the "Secret address in iCal
format" in the calendar's settings. Anyone who has it can read the calendar.

```ini
[Clock.Calendars]
Work = https://calendar.google.com/calendar/ical/…/basic.ics
```

The weather comes from [Open-Meteo](https://open-meteo.com/). Unless you set a `location`,
[ipinfo.io](https://ipinfo.io/) estimates it from your IP address.

Each theme has a short greeting at login. Speshell also plays a sound when a timer ends, a screenshot is saved
or the battery is critically low. Do Not Disturb silences all four. Under `[Sounds]`, set `volume = 0` to keep
them silent, or turn off just one, for example `hello = false`.

## Dictation

[TinyASR](https://github.com/dkaraush/tinyasr) transcribes on your computer as you speak, after a download of about
35 MB. Choose your language with `dictationLanguage` under `[Tools]`: it is English until you do. With a
[Gemini key](https://aistudio.google.com/apikey) in `dictationApiKey`, Google does it instead and detects the
language itself. The free tier is enough for one person, but Google may use what you say to improve its products.

Chromium and Electron apps need `--enable-wayland-ime --wayland-text-input-version=3` to be typed into.

## Themes

Choose one with `speshell theme open`. Most have a light and a dark version that follow the sun. Set `mode` under
`[Appearance]` to keep one. To use the theme’s wallpaper too, set `drawWallpaper = true` in the same section.

For your own, put pictures and a `theme.ini` in `~/.config/speshell/themes/NAME/`:

```ini
[Theme]
name = Sunset
effects = fire

[Colors]
base = #1d1315
text = #f3e3d3
accent = #f0702f
```

`effects` is a built-in theme's, or `none`. [Cosmos](shell/themes/cosmos/theme.ini) has every color, and `[Light]`
holds a light version's. Apps can follow the colors through `~/.local/share/speshell/palette.json` or matugen templates.

Add a short `hello.ogg` (Vorbis) beside `theme.ini` for a custom greeting. Without it, Sunset uses Fire’s greeting.

## Login screen

Install `greetd` and put this in `/etc/greetd/config.toml`. `--host sway` works too.

```toml
[default_session]
command = "speshell-greeter --host hyprland"
user = "greeter"
```

Then use it in place of your display manager, with your wallpaper and colors:

```sh
sudo systemctl enable greetd
sudo systemctl enable --now speshell-greeter-theme@$USER.path
```

## System manager

`speshell-system` keeps your computers' packages, services and files in text. It comes with Speshell, or alone as
`speshell-system-bin`.

```sh
speshell-system init    # write down this computer
speshell-system         # show what differs
speshell-system apply   # put it right
speshell-system update  # upgrade, then the same
speshell-system sync    # share the configuration between computers
```

Each computer has a `~/.config/speshell/system/HOSTNAME.conf`:

```text
use base hyprland
networkmanager
service NetworkManager
file ~/.bashrc
```

| Line | Does |
| --- | --- |
| `use MODULE` | Includes `MODULE.conf`, to share between computers |
| `PACKAGE` | Installs it, from the AUR with `paru` or `yay` |
| `service UNIT`, `user-service UNIT` | Enables it |
| `group NAME` | Adds you to it |
| `linger` | Starts your services at boot |
| `file PATH [NAME] [MODE]` | Puts `files/MODULE/NAME` there: a link in your home, a copy elsewhere |
| `on GLOB: COMMAND` | Runs it when those files change |
| `run COMMAND` | Runs it once |

Files it replaces are kept, and a system file's original comes back when you remove its line. `speshell-system help` has the rest.

To share it, keep `~/.config/speshell` in a private Git repository. `sync`, or `!sync` in the launcher, shows what it would
send and receive, then commits, pulls and pushes. After a while away from a computer, update it before you sync.

## Development

Install `base-devel git cargo just libxkbcommon wayland fontconfig`. `just build` builds, `just run` tries it on your
screen with settings of its own, and `just lint test` and `just smoke` check it. `just --list` has the rest, and
[AGENTS.md](AGENTS.md) how the code is laid out.

The website is this shell compiled for the browser. `just site --serve` builds it and `just site-publish` puts it
online. It needs Rust's `wasm32-unknown-unknown` target and `uv imagemagick noto-fonts wrangler`.

## License

Copyright © 2026 Victor Coscrato. Speshell is free software under the
[GNU GPL version 3 only](LICENSE), without warranty.
