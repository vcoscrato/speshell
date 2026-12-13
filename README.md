# Speshell

Speshell (pronounced *special*) is my Wayland desktop shell. The bar, launcher,
notifications, lock screen and desktop services run in one Rust process.
Slint and the animated themes share an OpenGL context.

![Fire with the clock panel open](.github/screenshots/fire.jpg)

[All eight themes](.github/screenshots/README.md) · [Configuration](shell/config.example.ini) · [Development](docs/development.md)

## Install on Arch Linux

Choose one x86_64 package. Both follow `main` and install the same command,
themes and systemd units.

| Command | Build |
| --- | --- |
| `paru -S speshell-bin` | Prebuilt by GitHub Actions, available after the first publication |
| `paru -S speshell-git` | Compiled locally with Cargo |

Accept the conflict prompt to switch packages. If you use [system modules](docs/system.md),
change the package there too. Upgrades leave `~/.config/speshell` and
`~/.local/share/speshell` alone. Run `speshell relaunch` to load an upgrade.

Moving from [Quickshell](https://github.com/vcoscrato/speshell/tree/quickshell)?
Stop any preview and log back in after upgrading. A missing `shaders` recipe means
Paru cached the old build instructions. Run `paru -S --redownload speshell-git`.

## Start a session

Run `speshell` in a Wayland session with layer-shell. Hyprland adds workspace
and display controls. For automatic startup and crash recovery, import the
session environment and start the packaged user service. This example uses Hyprland with Lua.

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

The service requires an active `graphical-session.target`, `WAYLAND_DISPLAY`
and `XDG_SESSION_ID`. The fallback starts Speshell without supervision.
Lock restore lets the restarted shell resume a locked session.

Use one notification server, polkit agent and locker. Speshell already runs
all three. If another tool handles idle time, set the `[Idle]` steps to zero.
Night light needs exclusive control of gamma.

## Try it

- Open the launcher to find an app or window, calculate `= sqrt(144)`, search
  with `? query`, or choose a [theme](docs/themes.md) with `!theme`.
- Run `speshell panel list` and `speshell panel toggle clock`. Scroll over the
  speaker or display button to change volume or brightness.
- Press the dictation shortcut to start, again to review, then again to type.
  Install `wtype` and `onnxruntime-cpu` for local CPU dictation. The first use
  downloads Parakeet (670 MB). To switch from an existing Whisper setup, set
  `dictationModel = parakeet` and leave `dictationLanguages` empty in `[Tools]`.
  For a language list or a custom Whisper model, use `whisper-cpp`.
- Run `speshell system` to preview changes to this machine’s packages, files
  and services. Read the [module guide](docs/system.md) before applying them.
- Use `speshell help` for commands and `speshell msg` for live IPC verbs.

Edit `~/.config/speshell/config.ini` after first launch. Changes apply on save.
Invalid edits keep the last valid settings. With weather enabled, a blank
location uses [ipinfo.io](https://ipinfo.io/) to estimate your location.
The forecast comes from [Open-Meteo](https://open-meteo.com/).

## Optional login screen

For greetd with Hyprland, edit `/etc/greetd/config.toml`.

```toml
[default_session]
command = "speshell-greeter"
user = "greeter"
```

Enable `greetd` in place of your display manager. Enable and start
`speshell-greeter-theme@$USER.path` to copy the selected wallpaper and colors
to `/var/lib/speshell/theme`. Put greeter monitor settings in `/etc/speshell/greeter.lua`.

## License

Copyright © 2026 Victor Coscrato. Speshell is free software under the
[GNU GPL version 3 only](LICENSE), without warranty. The [Tabler icons](shell/icons/tabler/NOTICE.md)
retain their MIT license.
