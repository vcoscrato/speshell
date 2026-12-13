# Speshell

<a href="https://slint.dev/"><img src="docs/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" width="148" /></a>

This is Speshell, pronounced *special*: my desktop shell for Wayland. Why is it special, you may ask? Well, because it's mine. Borrow whatever is useful.

Speshell runs the bar, panels, launcher, notifications, lock screen and desktop services in one Rust process. [Slint](https://slint.dev/) draws the interface and shares an OpenGL context with the themes’ animated effects. The same binary runs the login screen in greeter mode.

<p align="center">
  <img src=".github/screenshots/fire.jpg" width="100%" alt="Speshell's bar with the clock panel open and a timer running, in the Fire theme" />
  <img src=".github/screenshots/cosmos.jpg" width="100%" alt="The theme gallery previewing the Cosmos theme" />
</p>

<p align="center"><a href=".github/screenshots/README.md">See every theme</a></p>

## Features

- A bar on every screen: workspaces, the clock with the weather and your timers, the playing track, the tray, and a button for each panel
- Clock panel: a clock face in the theme's style beside the month, and a button that opens your calendar in the browser (`[Clock] calendarUrl`)
- Weather panel: the conditions now, the next hours, and the week
- Panels for audio output and input, displays and brightness, network (Wi-Fi, NetworkManager's VPN and WireGuard profiles, and Tailscale), Bluetooth, battery, notifications with Do Not Disturb, media, power, Markdown notes, clipboard history, and tools
- On a laptop: the battery's charge in the bar, low-battery warnings, dimming, locking, and sleeping on idle, hibernating, a lower brightness on battery, locking before the lid sleeps it, the laptop's display off while docked with the lid closed, and an OSD for brightness, the keyboard backlight, the microphone, the touchpad, and airplane mode (see [Laptops](#laptops))
- Launcher: apps, open windows and apps hidden in the tray, a calculator, web searches and your own bangs
- Theme gallery: every theme over its wallpaper, previewed full screen in its own colors with its clock face, then its wallpapers to pick from
- System: the machine's packages, services, groups, and files declared in plain-text modules, applied and updated from the launcher or a terminal (see [System](#system))
- Lock screen, login screen (greetd), and password prompts (polkit) in the theme: its wallpaper, its clock face, and its colors (see [Lock, login, and passwords](#lock-login-and-passwords))
- Tools: timers, dictation, copy text from the screen (OCR), screenshots, screen recording, QR codes, color picker
- What's running, as chips in the bar: screen recording, dictation, and anything that publishes over IPC
- Themes with wallpapers and animated effects, and other apps themed to match

Panels for missing hardware or tools hide themselves. Speshell runs on any Wayland compositor with layer-shell; on [Hyprland](https://hyprland.org/) it also shows workspaces in the bar and arranges displays.

## Requirements

OpenGL through libglvnd (Mesa or NVIDIA), PipeWire with its PulseAudio server (`pipewire-pulse`) and WirePlumber, NetworkManager, BlueZ, UPower, polkit, PAM, curl, jq, sudo, and Python with pyalpm (`speshell system`). The package's `depends` are the full list. Building from source also requires Rust's `cargo`.

Optional: the `optdepends` in [`packaging/PKGBUILD`](packaging/PKGBUILD), each with what it adds, such as Hyprland for the workspaces and the Displays panel; the tools' programs are also under [Tools](#tools).

## Install

### Upgrading from Quickshell

The native package replaces the Quickshell version of Speshell. It keeps the `speshell` command, the user service, your config and your data. After upgrading, log out and back in so the desktop starts a single shell with the new binary. Stop any separate preview first.

If Paru reports that the justfile has no `shaders` recipe, it has cached the Quickshell build instructions. Run `paru -S --redownload speshell-git` to fetch the native recipe. Cargo now embeds the shaders during the build.

The `quickshell` branch preserves the last [Quickshell](https://quickshell.outfoxxed.me/) version at commit `042a13f`.

### Arch Linux

Choose one AUR package. Both install the same command, user service and themes.

| Package | What you get | Install |
| --- | --- | --- |
| `speshell-bin` | Prebuilt x86_64 [releases](https://github.com/vcoscrato/speshell/releases), available after the first release | `paru -S speshell-bin` |
| `speshell-git` | The latest commit, compiled locally | `paru -S speshell-git` |

To switch, accept the prompt to remove the other package. If your system modules name the old package, update that entry too. Both packages provide `speshell`.

Or build from a clone with

```bash
git clone https://github.com/vcoscrato/speshell.git
cd speshell/packaging
makepkg -si
```

Start it with your session, and bind the launcher to a key. The package's user unit, `speshell.service`, runs it under `graphical-session.target` and starts it again if it crashes, which matters because the lock, the password prompts, and notifications live in it. It needs the session's environment imported into systemd and `graphical-session.target` active, as a session target bound to it does; without them it fails to start, and Speshell starts on its own instead. On Hyprland:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("dbus-update-activation-environment --systemd --all && systemctl --user start hyprland-session.target; "
        .. "systemctl --user start speshell.service || speshell --no-duplicate --daemonize")
end)

hl.bind("SUPER + SPACE", hl.dsp.exec_cmd("speshell launcher toggle"))
hl.bind("SUPER + C", hl.dsp.exec_cmd("speshell panel toggle clock"))
```

Speshell dims, locks, and sleeps on idle by itself (see [Laptops](#laptops)), so leave hypridle or swayidle out, or set the `[Idle]` steps to 0.

`speshell.service` runs `/usr/bin/speshell --no-duplicate`; started by hand, `--no-duplicate` leaves a running Speshell be, and `--daemonize` starts it in the background. The first run seeds `~/.config/speshell/config.ini`; upgrades never touch it or `~/.local/share/speshell`.

## The bar

The Speshell mark at the left opens the launcher, followed by the screen's workspaces. The clock sits in the middle and opens the clock panel; the playing track sits before it, its cover opening the player, and the weather, your timers, and what's running after, opening the forecast and each timer. A dictation or a screen recording shows there as a chip with its running time: click it to stop, and a stopped dictation's to type it; right-click a dictation to discard it. The tray and the panel buttons fill the right. Scroll over the speaker, microphone, or display button to change the volume or brightness, and right-click the speaker or microphone to switch devices.

`speshell panel open|toggle NAME` opens a panel from a keybinding; `speshell panel list` names them.

## Configuration

Options are in `~/.config/speshell/config.ini`, opened from the Power panel's header, and documented by [`config.example.ini`](shell/config.example.ini). Edits apply on save; an invalid file keeps the previous settings and shows the error.

The weather, on with `[Weather] enabled`, comes from [Open-Meteo](https://open-meteo.com/) for `[Weather] location`, or, left empty, for where [ipinfo.io](https://ipinfo.io/) places your IP address. Click the place in the weather panel's header to change it. Units follow your locale's measurement system.

## Launcher

`speshell launcher [open|close|toggle]`

| Input | Result |
|---|---|
| text | Apps by name, initials, or fuzzy match, each app's open windows first, by app or title; a web search if nothing matches |
| `2 * (8 + 4)`, `= sqrt(144)` | Calculator; Enter copies the result |
| `!yt query` | A bang from `[Launcher.Bangs]` |
| `? query` | Search with `[Launcher] searchUrl` |
| `!theme`, or "themes" | Open the theme gallery |
| `!wallpaper`, or "wallpapers" | Pick another wallpaper of the current theme |
| `!mirror` | Mirror the displays, or extend them again |
| `!apply`, `!update` | Apply your system modules, or update the system and then apply them, in a terminal |

Unknown bangs go to the search engine, so its own bangs work too. Up and Down move through the results, Page Up and Page Down a page at a time, and Home and End to the first and last; Tab completes a bang.

A window result focuses it, switching workspace or showing the scratchpad it's on. An app closed to the tray, such as Steam or Discord, shows as hidden in the tray, and its result brings the window back. Clicking a notification does the same for the app that sent it, after its own action: a toast, or a row in the Notifications panel, where the arrow expands a long one.

## Tools

The **Tools** panel sets up timers and runs each tool whose programs are installed; the others don't show. Areas are picked with a selection in the theme's colors, and results arrive as toasts. A tool run from the panel closes it first; run from a keybinding, it leaves an open panel on screen, so a screenshot can show it.

Its Timer row puts a new timer in the bar and opens it there: name it if you like, then pick a preset, or type a length like `25`, `1h30`, or `90s`, or an end time like `at 21:30`. Each timer stays in the bar until it ends, when a notification arrives even through Do Not Disturb. Click one to rename it, add 1, 5, or 10 minutes, pause, or stop it; scroll over it to change it by a minute, and right-click to pause or resume. `speshell timer` starts and controls timers too, acting on the one that ends first when given no name.

| Tool | Does | Needs |
|---|---|---|
| Dictation | Shows what you say as you say it, then types it into the focused window or copies it | `pipewire-audio`, `whisper-cpp`, `wtype`, optionally `wl-clipboard` (Copy) |
| Copy text | Copies the text in an area | `grim`, `slurp`, `tesseract` and a `tesseract-data-*` per language, `wl-clipboard` |
| Screenshot | Saves an area or the screen to Pictures/Screenshots and copies it; Annotate opens it in Swappy | `grim`, `slurp`, `wl-clipboard`, optionally `swappy` |
| Record | Records an area or the screen, with sound, to Videos/Recordings until run again | `wf-recorder`, `slurp` |
| Scan code | Copies a QR code or barcode, offering to open links | `grim`, `slurp`, `zbar`, `wl-clipboard` |
| Pick color | Copies a pixel's hex color | `hyprpicker`, `wl-clipboard` |

Dictation opens a card under the bar's right end and shows your words as Whisper hears them, the last few dimmer until they settle. Run it again to stop listening, and the card holds the text: click it to fix a word, then Type puts it into the focused window and Copy puts it on the clipboard. Nothing goes to either until you ask, so it doesn't matter where you were when you started. Run it a third time to type it, as soon as you let go of the keys. Drag the card anywhere and it stays there, or back under the bar to dock it. The first dictation downloads the model; it then stays loaded for a few minutes after each one, so the next starts at once.

`[Tools]` in the config sets the OCR and dictation languages, dictation vocabulary, the Whisper model, and how long it stays loaded. Bind them with `speshell tool`:

```lua
hl.bind("SUPER + D", hl.dsp.exec_cmd("speshell tool dictate"))
hl.bind("SUPER + SHIFT + D", hl.dsp.exec_cmd("speshell tool dictate cancel"))
hl.bind("Print", hl.dsp.exec_cmd("speshell tool screenshot"))
hl.bind("SHIFT + Print", hl.dsp.exec_cmd("speshell tool ocr"))
hl.bind("SUPER + R", hl.dsp.exec_cmd("speshell tool record"))
hl.bind("SUPER + SHIFT + R", hl.dsp.exec_cmd("speshell tool record screen"))
```

Dictation types through `wtype`'s virtual keyboard, and first waits for the keys that ran it to come up, since a Super still held down would turn the typed letters into shortcuts. This rule rules that out for good:

```lua
hl.device({ name = "hl-virtual-keyboard-wtype", keybinds = false, share_states = 0 })
```

## Power

`[Power] mode` sets how much power the system and Speshell use, and `saverOnBattery` switches to saver while the laptop is unplugged; [`config.example.ini`](shell/config.example.ini) says what each mode does. A laptop sets both in the Battery panel; a desktop picks the mode in the Power panel.

## Lock, login, and passwords

**The lock screen** covers every screen with the theme's wallpaper, its clock face, and the date, over a password field that PAM checks as a login would (`/etc/pam.d/login`, so faillock's waits apply). Lock from the Power panel, with `speshell lock`, or `loginctl lock-session`; idling, sleep, and hibernate lock first, and sleep waits until the lock is on every screen, so waking shows it at once. The keyboard layout shows under the field when you switch between several. Bind it in place of a locker:

```lua
hl.bind("SUPER + L", hl.dsp.exec_cmd("speshell lock"))
hl.config({ misc = { allow_session_lock_restore = true } })
```

The lock outlives a crash: Hyprland keeps the session locked, and a Speshell started again, as `speshell.service` does, is locked from its first frame, which `allow_session_lock_restore` lets it do. Without the unit, from a console (Ctrl+Alt+F3), `hyprctl --instance 0 dispatch 'hl.dsp.exec_cmd("speshell")'` starts it. An upgrade doesn't touch the running Speshell: Relaunch, in the Power panel's header, or `speshell relaunch` starts the new one (restarting `speshell.service` when it runs under it).

A PAM step after the password, such as a one-time code or a new password once the old one expires, asks in the same field, with PAM's own question.

**Password prompts**: Speshell is the session's polkit agent, so `pkexec` and apps asking for an administrator's password ask over the focused screen. Don't also start another agent, such as `polkit-kde-agent` or `hyprpolkitagent`.

**The login screen** runs under [greetd](https://sr.ht/~kennylevinsen/greetd/) as `speshell --greeter` in a bare Hyprland, showing the theme you last had: the users' accounts, the Wayland sessions, and sleep, restart, and power off, remembering whom and what you picked. In `/etc/greetd/config.toml`:

```toml
[default_session]
command = "speshell-greeter"
user = "greeter"
```

Then `systemctl enable greetd` in place of your display manager, and `systemctl enable --now speshell-greeter-theme@$USER.path`, which copies your theme's colors and wallpaper to `/var/lib/speshell/theme` whenever it changes (the login screen can't read your home, wherever it is). The keyboard follows `localectl set-x11-keymap`; `/etc/speshell/greeter.lua`, if present, adds Hyprland settings for the login screen, such as monitors. To unlock KDE Wallet or GNOME Keyring at login, add their PAM lines to `/etc/pam.d/greetd`; KDE Wallet also needs `/usr/lib/pam_kwallet_init` run at the start of the Hyprland session, before anything asks for a secret. If the monitor stays black for a moment after login, the console between the two Hyprlands runs another mode: set it to Hyprland's with the kernel's `video=` parameter, such as `video=1920x1080@300`.

## System

`~/.config/speshell/system/` declares the machine. Each module is a `.conf` file of packages, services, groups, where its files go, and commands, with the files it places under `files/`. A file placed in your home is linked, and one placed elsewhere copied as root. A machine applies the module named after its hostname, whose `use` lines bring in the rest, so one directory serves every machine, and it stays yours, like `config.ini`.

```
# nave.conf
use base hyprland
keyd
file /etc/keyd/default.conf keyd.conf

# hyprland.conf
hyprland
greetd
service greetd
file ~/.config/hypr
```

`speshell system` shows what differs on the machine and what applying would do. `speshell system apply` brings the machine to what its modules say: it installs and removes packages, places files and runs their commands, enables services, and puts you in groups, undoing each of those a module no longer asks for, then runs the one-time commands this machine hasn't. `speshell system update` updates the system first. Both ask as pacman, paru, and sudo do, so they run in a terminal: `!apply` and `!update` in the launcher open one for them, which stays for you to read the result. `speshell system init` starts them from what the machine has, and [shell/system](shell/system/README.md) has the whole syntax.

## Laptops

Speshell treats a laptop as one: what follows shows with a battery, a backlight, or a lid, and stays out of the way on a desktop.

**The bar** shows the battery's charge beside its icon, unless the laptop rests plugged in, full or held at a charge limit. Below `[Battery] lowLevel` (20%) the icon turns yellow and a notification says how long is left; below `criticalLevel` (10%) it turns red and a notification stays on screen, through Do Not Disturb, until you plug in. UPower's own critical action, hibernating or powering off at 2%, still runs after.

Short of room on the screen, the bar goes compact before it grows past the edge: the clock drops the date, the weather its temperature, and the timers and chips their names.

**The Battery panel** shows the charge, the time to full or empty, the power draw, and the battery's health (its capacity against its design), and the charge of devices like a mouse or headphones.

**Idle**, by `[Idle]`, on battery only: after 2 minutes the screen dims and the keyboard backlight goes off, at 5 the session locks, at 6 the displays turn off (Hyprland), and at 15 the laptop sleeps. Input undoes each step. Apps can hold idling off, as video players do; playing media holds off sleep; and **Keep awake**, the cup in the bar on battery, or `speshell awake on`, holds it all off until turned off. Whatever puts the system to sleep, closing the lid included, locks first.

**Hibernate** shows in the Power panel when logind can hibernate (a swap that fits memory, and resume set up), and locks first as Sleep does.

**On battery**, by `[Backlight] batteryPercent` or beside the brightness in the Displays panel: unplugging lowers the screen to that at most, and plugging in brings it back, unless you turned it up since.

**Night light**, by `[NightLight]`: the Displays panel's header and `speshell nightlight toggle` warm every display to `temperature` (4000 K), through the compositor's gamma control (`wlr-gamma-control`, as Hyprland and Sway have it). Only one program can hold a display's gamma, so don't also run hyprsunset, gammastep, or wlsunset.

**The lid**: with another display on, closing the lid turns the laptop's display off (Hyprland), and opening it, or unplugging the last other display, brings it back as it was.

**Keys**: the OSD shows changes made outside Speshell's panels: volume, brightness, the keyboard backlight, the microphone's mute, the touchpad, and airplane mode, whether `speshell`, `brightnessctl`, or `wpctl` made them. Airplane mode is also in the Network panel's header, the keyboard backlight beside the laptop display's brightness in the Displays panel.

```lua
hl.bind("XF86MonBrightnessUp", hl.dsp.exec_cmd("speshell brightness up"), { locked = true, repeating = true })
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd("speshell brightness down"), { locked = true, repeating = true })
hl.bind("XF86KbdBrightnessUp", hl.dsp.exec_cmd("speshell brightness keyboard"), { locked = true })
hl.bind("XF86TouchpadToggle", hl.dsp.exec_cmd("speshell touchpad toggle"), { locked = true })
hl.bind("XF86RFKill", hl.dsp.exec_cmd("speshell airplane toggle"), { locked = true })
hl.bind("XF86AudioMicMute", hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle"), { locked = true })
```

On battery, Balanced also runs the theme's effects at 30 fps.

## Themes

Speshell ships Cosmos (the default), four elements (Fire, Air, Water, and Earth), Relâmpago, a racing theme, Sugar, a confectionery theme, and Christmas. Each has a palette, painted wallpapers, launcher and wallpaper effects, themed slider and switch knobs with small effects as you use them, and a clock face (see [shell/themes](shell/themes/README.md)). Pick one in the theme gallery: open Themes from the launcher (`!theme`), or run `speshell theme open`. For another wallpaper of the theme you have, open Wallpapers (`!wallpaper`, or `speshell wallpaper open`), which goes straight to its wallpapers.

The gallery fills the screen with the theme it previews: its wallpaper, its colors on the whole shell, its palette, and its clock face, ticking. It goes in two steps. First the themes line up along the bottom, each over its wallpaper in its own colors; ←/→ (or the scroll wheel) moves between them. Enter goes on to the theme's wallpapers, when Speshell draws them and the theme has more than one, or applies the theme otherwise. There the wallpapers line up in its place, each at full card size, ←/→ moves between them, and Enter applies the theme with the one shown. Typing filters either step, Esc goes back a step and then closes without changing anything, and Surprise me previews a theme, or a wallpaper, at random.

Each theme comes in behind with its own wallpaper transition, as it would on the desktop; a wallpaper of the same theme fades in, so running through them stays smooth. A quick run of moves, or a held key, waits for you to stop before playing one, and a move during a transition carries off whatever is on screen, so nothing jumps. Applying keeps what you are already looking at: the gallery's interface fades, any transition still playing finishes, and the desktop takes the theme underneath without playing it again, so only the bar comes back. Other screens play the transition as usual.

Speshell draws the desktop background only with `[Appearance] drawWallpaper` on, so another wallpaper tool can stay in charge. `[Appearance]` also sets each kind of effect's speed and a shuffle at launch, and `[Power] mode` the effects' frame rate, as [`config.example.ini`](shell/config.example.ini) describes.

Each theme remembers the wallpaper last set for it, so switching back to a theme brings that wallpaper back; a theme you have not picked a wallpaper for starts with its first.

A theme is a folder with an optional `theme.ini` and any images. Add your own under `~/.config/speshell/themes`; a folder named after a shipped theme adds wallpapers to it, and its `theme.ini` replaces the shipped one.

```ini
# ~/.config/speshell/themes/sunset/theme.ini
[Theme]
name = Sunset
description = Dusk over the sea, shown in the theme gallery.
effects = fire

[Colors]
base = #1d1315
text = #f3e3d3
accent = #f0702f
```

Use the color names in [`shell/themes/cosmos/theme.ini`](shell/themes/cosmos/theme.ini) and values in `#rrggbb` format. Missing colors come from Cosmos, except that `accent` follows your theme’s `peach`. Set `effects` to the name of a [built-in theme](shell/themes/README.md) or use `effects = none` to turn them off.

### App themes

Other apps can follow the theme. Speshell writes the active palette to `~/.local/share/speshell/palette.json` in [matugen](https://github.com/InioX/matugen)'s JSON format and, when it changes, sets GTK's `color-scheme` to the theme's light or dark and runs `matugen json` on it if `~/.config/matugen/config.toml` exists. matugen renders the templates listed there and runs their hooks, so which apps follow, and how they reload, is up to that config. If matugen fails, a notification shows its error.

Templates see each color under Speshell's names (`{{colors.accent.default.hex}}`, `colors.base`, `colors.surface0`, …), under the Material names matugen templates use (`colors.primary`, `colors.surface_container`, `colors.on_surface`, …), and as base16 (`{{base16.base0d.default.hex}}`), so templates written for matugen work as they are. Each hue also comes as tints over `base` for apps without transparency: `colors.green_15`, `green_30`, and `green_50` are green at that percent. `{{mode}}` is `dark` or `light`, from the theme's `base` color.

The file is rewritten only when the palette changes, so restarting Speshell leaves the apps alone. After editing the matugen config, run `matugen json ~/.local/share/speshell/palette.json` to render it.

## The speshell command

`speshell` starts the shell. Desktop commands such as `speshell launcher toggle` start it if needed. They use `$XDG_RUNTIME_DIR/speshell/ipc.sock` by default. Set `SPESHELL_SOCKET` to an absolute path to use another socket.

Use `speshell help` for the command list and `speshell system help` for the system manager. `speshell msg` lists the running shell’s IPC commands and fails if no shell is listening.

## Development

The Rust is in `src/`, a folder per part of the shell; `shell/` holds what it reads at run time (themes' colors and wallpapers, icons, scripts, the login screen's files, `speshell-system`), installed as it is to `/usr/share/speshell`.

```bash
just lint test       # cargo fmt and clippy, shellcheck, ruff; cargo test and the Python tests
just run             # this checkout's shell beside your session's, with scratch config and data
tests/rig/rig.sh build  # build the headless desktop image once
just smoke           # exercise the running shell inside Docker
just paint fire      # render a theme's painted wallpapers from their shaders
```

`just lint` needs `shellcheck` and `ruff`. Use `just format` for Rust and Python. To install a package from the checkout with uncommitted changes included, use `just local-package-install`.

See the [development guide](docs/development.md), [headless tests](tests/rig/README.md), [theme guide](shell/themes/README.md) and [agent instructions](AGENTS.md).

## Licensing

Speshell’s source is under the [MIT license](LICENSE). The desktop binary includes Slint under the [Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0](LICENSES/LicenseRef-Slint-Royalty-free-2.0.md). If you redistribute a build, keep the official badge visible on a public project or download page, or use the in-app attribution described in section 2.

Icons are a subset of [Tabler Icons](https://github.com/tabler/tabler-icons) (MIT), in `shell/icons/tabler/`, and a few of Speshell's own in their style, in `shell/icons/speshell/`.
