# Manage an Arch machine

`speshell-system` is a standalone Rust CLI and library. It needs neither a desktop
session nor Slint. Install `speshell-system-bin` or `speshell-system-git` alone,
or build just the manager with `cargo build --release --locked -p speshell-system`.
Both shell packages pull in the corresponding manager. `speshell system` forwards
the same arguments, including the launcher’s `!apply` and `!update` shortcuts.
Existing modules, saved state and originals need no migration.

Run `speshell-system` to preview changes. `speshell system init` creates a module
from the current machine. Use `speshell system help` for the full CLI.

Keep modules in `~/.config/speshell/system/`. Speshell starts with
`<hostname>.conf` (case insensitive) and follows `use` recursively. A laptop and
a desktop can share `base.conf` and select different hardware modules.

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

## Declarations

- A package name selects a repository or AUR package. Install paru or yay for
  AUR packages. An installed provider also counts. List individual packages
  for pacman groups.
- `service` and `user-service` enable units. `%u` expands to your username.
  `group` adds membership at next login. `linger` starts user services at boot.
- `file PATH [NAME] [MODE]` reads `files/<module>/NAME`. NAME defaults to the
  destination basename without its leading dot. The example uses
  `files/laptop/bashrc` and `files/laptop/keyd.conf`. Directories expand file by file.
- `on GLOB: COMMAND` runs once after matching files change in any included module.
  `*` crosses directories. Commands for `~/` run as you, those for `/` as root.
- `run COMMAND` runs as you in the module’s files directory if present. It runs
  once per machine, repeats after edits and retries after failure. Removing
  the line cannot undo it. Review commands before applying modules.
- An unquoted `#` at the start or after whitespace begins a comment.

## File ownership

Home files are symlinks. Speshell reports conflicts and leaves unrelated links
alone. `speshell system adopt FILE` takes your edits into the module.
`speshell system restore FILE` restores the link and saves the replaced file in
`~/.local/share/speshell/system/replaced/`.

System files are copied as root. Default modes are 644, 755 for executables
and 440 under `/etc/sudoers.d`. Sudoers changes must pass visudo.
Originals go in `/var/lib/speshell/system/originals/`. Removing a declaration
restores the original, recovers a package file from pacman’s cache or deletes
a file Speshell created. Files with unknown history or a missing package
archive stay in place. Check the plan for each path.

## Apply

Run `speshell system apply` or launch `!apply`. The manager installs replacements first,\nletting pacman handle conflicts. It then retires old units, groups, linger\nsettings and obsolete packages, places files, reloads systemd if needed,
runs change hooks, enables memberships and units, then runs one-time commands.
The last applied state lives in `~/.local/share/speshell/system/state.json`.

`speshell system update` (`!update`) upgrades the system first. It asks before
removals or demotions. Unmanaged packages are only reported unless explicitly
selected with `apply --remove PACKAGE`. Only one apply or update can run at once.
`--yes` skips the plan prompt. Package managers and sudo can still prompt.
