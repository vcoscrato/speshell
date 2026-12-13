# Headless desktop tests

The rig runs Sway, Mesa, PipeWire and private D-Bus sessions inside Docker.
It mounts the checkout's `shell/` and release binary read-only. Only the output
directory is writable from the container. Keep all test data synthetic.

```bash
tests/rig/rig.sh build
just smoke
just smoke "$HOME/.cache/speshell-explore/smoke"
```

The smoke test starts a new container, checks recovery from a broken config,
checks that tiled windows leave the bar visible and floating popups can cover it,
exercises notes, notifications and timers, and renders the clock panel in two themes.
On OpenGL it checks the Cosmos launcher orbits on screen and in a snapshot. A virtual keyboard then
enters `=2+3` in the launcher and the test checks that the clipboard contains `5`.
It checks Bluetooth detection and media playback, then starts a second shell
on the same bus to check the tray and notification handover.
Passing an output directory keeps the logs and PNGs.
Without one, successful runs remove their temporary files. Failures retain the
output and print its location.

## Interactive checks

```bash
just rig start demo
tests/rig/rig.sh bg demo /build/speshell
tests/rig/rig.sh run demo /build/speshell msg
tests/rig/rig.sh run demo /build/speshell panel open clock
tests/rig/rig.sh run demo grim /out/clock.png
tests/rig/rig.sh run demo /build/speshell msg quit
tests/rig/rig.sh stop demo
```

The default directory is `~/.cache/speshell-explore/rig-demo`. Review
`bg.log` for shell messages. Use `rig.sh run` for subsequent commands so a
source change does not rebuild the binary mounted in the running container.
Start a fresh container after rebuilding.

Use `msg snap panel /out/panel.png` to capture just the Slint window. Use
`grim` inside the rig to see compositor placement, dimming and focus across
windows. To inspect the software fallback, start the shell with
`rig.sh bg demo env SPESHELL_RENDERER=software /build/speshell`.

## Test fixtures

| Feature | Fixture |
| --- | --- |
| Sound and media | Two virtual sinks and two sources. Run `mpris Player` for a player with cover art. |
| Tray and menus | `sni Example --themed rig-app` publishes an item and menu. |
| Networking | Start `netrig start` before the shell for simulated NetworkManager, BlueZ, Tailscale and rfkill. |
| Power | Run `rigpower mocks`, `rigpower setup` and `rigpower laptop`. Set `XDG_SESSION_ID=c1` on the shell. |
| Displays | [display.py](display.py) describes the synthetic backlight and monitor setup. [gammaspy.py](gammaspy.py) captures gamma ramps. |
| Input | `vptr` drives a synthetic pointer. With the first virtual keyboard, allow Sway time to bind it with `wtype -k Shift_L -s 400` before typing. |
| Dictation | [whisper_stub.py](whisper_stub.py) reads test replies from `/out/whisper_reply.json`. |
| Authentication | [polkit.sh](polkit.sh) and [greetd.sh](greetd.sh) run inside the container with the accounts created by the Dockerfile. |

With `netrig` running, open the network panel and select **Rig Studio**.
Two saved profiles share that SSID. The first belongs to an old adapter.
The shell should connect through the current one without a password prompt.
Check for `connected=Rig Studio` in `speshell msg network status`. Selecting
**Rig Office** should still ask for a password after authentication fails.

The rig cannot establish real laptop power draw, hardware behavior, native
Hyprland placement or user systemd unit behavior. The laptop check temporarily
stops the user service and requires a separate, intentional hardware test.

## Package checks

`tests/rig/rig.sh package` builds the current **commit** with makepkg in an
Arch container. Run `tests/rig/rig.sh install PATH_TO_PACKAGE`, then
`tests/rig/rig.sh start demo installed`. Use `/usr/bin/speshell` in that
container. This checks the installed asset paths without mounting the checkout.
