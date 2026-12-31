use crate::{
    Host, Plan, Record,
    config::Placement,
    files,
    machine::{Machine, command, packages, run},
    plan::effective_mode,
    plan::{Change, FileAction},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

const ORIGINALS: &str = "/var/lib/speshell/system/originals";

impl Plan {
    /// Apply the preview and journal completed files and commands. Hold the
    /// guard from [Host::lock] from before planning through the end of apply.
    pub fn apply(mut self) -> Result<()> {
        self.apply_packages()?;
        self.apply_units(false)?;
        self.apply_groups(false)?;
        let machine = self.retire_packages()?;
        self.place_files(&machine)?;
        self.apply_groups(true)?;
        self.apply_units(true)?;
        self.state.ran.retain(|c| self.desired.runs.contains_key(c));
        for change in &self.changes {
            if let Change::Run { command, module } = change {
                println!(":: Running {command}");
                let dir = self.host.config.join("files").join(module);
                run(Command::new("bash").args(["-c", command]).current_dir(if dir.is_dir() { &dir } else { &self.host.home }))?;
                self.state.ran.push(command.clone());
                self.state.save(&self.host)?;
            }
        }
        self.state.save(&self.host)
    }

    // Keep installed providers until the replacement transaction succeeds. Pacman
    // handles conflicts in that transaction. Never remove a newly selected provider.
    fn apply_packages(&self) -> Result<()> {
        let mut install = vec!["-S", "--needed", "--"];
        for item in &self.changes {
            if let Change::Install(name) = item {
                install.push(name);
            }
        }
        if install.len() > 3 {
            packages(&install)?;
        }
        Ok(())
    }

    fn retire_packages(&mut self) -> Result<Machine> {
        let machine = Machine::open()?;
        let mut wanted = self.desired.packages.clone();
        let explicit = machine.explicit();
        let mut mark = Vec::new();
        for name in &self.desired.packages {
            let provider = machine.provider(name).with_context(|| format!("{name} is still missing. Stopping before removing packages"))?;
            if !explicit.contains(&provider) && !mark.contains(&provider) {
                mark.push(provider.clone());
            }
            wanted.insert(provider);
        }
        if !mark.is_empty() {
            run(command(true, "pacman", &["-D", "--asexplicit", "--"]).args(mark))?;
        }
        let mut demote = Vec::new();
        let mut candidates = Vec::new();
        for item in &self.changes {
            if let Change::Remove(name) | Change::Demote(name, _) = item
                && explicit.contains(name)
                && !wanted.contains(name)
            {
                if matches!(item, Change::Demote(..)) {
                    demote.push(name.as_str());
                } else {
                    candidates.push(name.as_str());
                }
            }
        }
        // Installs can add dependents. Only reconsider packages approved for removal.
        let mut remove = Vec::new();
        for (name, users) in machine.remaining_users(candidates)? {
            if users.is_empty() {
                remove.push(name);
            } else {
                demote.push(name);
            }
        }
        if !demote.is_empty() {
            run(command(true, "pacman", &["-D", "--asdeps", "--"]).args(demote))?;
        }
        if !remove.is_empty() {
            run(command(true, "pacman", &["-Rns", "--"]).args(&remove))?;
        }
        self.state.packages = wanted.into_iter().collect();
        self.state.save(&self.host)?;
        // File restoration needs the owners left after pacman removed the batch.
        if remove.is_empty() { Ok(machine) } else { Machine::open() }
    }

    fn apply_units(&mut self, on: bool) -> Result<()> {
        for user in [false, true] {
            let units: Vec<_> = self
                .changes
                .iter()
                .filter_map(|item| match item {
                    Change::Unit { unit, user: u, enable } if *enable == on && *u == user => Some(unit),
                    _ => None,
                })
                .collect();
            if !units.is_empty() {
                let mut cmd = command(!user, "systemctl", &[]);
                if user {
                    cmd.arg("--user");
                }
                run(cmd.args([if on { "enable" } else { "disable" }, "--now", "--"]).args(units))?;
            }
        }
        if on {
            self.state.services = self.desired.units.iter().map(|(user, unit)| format!("{} {unit}", if *user { "user" } else { "system" })).collect();
            self.state.save(&self.host)?;
        }
        Ok(())
    }

    fn apply_groups(&mut self, on: bool) -> Result<()> {
        for change in &self.changes {
            match change {
                Change::Group { group, join } if *join == on => run(&mut command(true, "gpasswd", &[if on { "-a" } else { "-d" }, &self.host.user, group]))?,
                Change::Linger(linger) if *linger == on => {
                    run(&mut command(true, "loginctl", &[if on { "enable-linger" } else { "disable-linger" }, &self.host.user]))?;
                }
                _ => {}
            }
        }
        if on {
            self.state.groups = self.desired.groups.iter().cloned().collect();
            self.state.linger = self.desired.linger;
            self.state.save(&self.host)?;
        }
        Ok(())
    }

    fn place_files(&mut self, machine: &Machine) -> Result<()> {
        use FileAction::*;
        let mut changed_paths = Vec::new();
        for step in &self.changes {
            let Change::File { target, action, keep, changed } = step else { continue };
            println!("  {}", step.describe(&self.host));
            let file = self.desired.files.get(target);
            let mut changed = *changed;
            let first_touch = !self.state.files.contains_key(target) && matches!(action, Copy(_) | Mode(_) | Keep);
            let kept = (*keep || first_touch) && keep_original(target)?;
            match action {
                Link => files::link(&file.unwrap().source, target)?,
                Copy(mode) => {
                    let source = &file.unwrap().source;
                    changed = root_copy(source, target, *mode)?;
                }
                Mode(mode) => set_mode(target, *mode)?,
                Unlink => {
                    if files::managed(target, &self.host.config) {
                        fs::remove_file(target)?;
                    }
                }
                Delete | Reinstate(_) => restore_from_package(machine, target, action)?,
                Restore => root_restore(target)?,
                Keep | Forget(_) => {}
            }
            if changed {
                changed_paths.push(target.clone());
            }
            let previous = self.state.files.remove(target);
            if let Some(rec) = record(&self.host, file, previous.as_ref(), kept)? {
                self.state.files.insert(target.clone(), rec);
            }
            self.state.save(&self.host)?;
        }
        // Keep up-to-date records for unchanged files and drop links the user took over.
        let mut records = BTreeMap::new();
        for (target, file) in &self.desired.files {
            if target.starts_with(&self.host.home) {
                if files::linked(target, &file.source) {
                    records.insert(target.clone(), Record::Link { module: file.module.clone() });
                }
            } else if let Some(prev) = self.state.files.get(target) {
                records.insert(target.clone(), prev.clone());
            } else if let Some(r) = record(&self.host, Some(file), None, false)? {
                records.insert(target.clone(), r);
            }
        }
        self.state.files = records;
        self.state.save(&self.host)?;
        for user in [false, true] {
            if changed_paths.iter().any(|p| p.starts_with(&self.host.home) == user && p.iter().any(|c| c == "systemd")) {
                run(&mut command(!user, "systemctl", if user { &["--user", "daemon-reload"] } else { &["daemon-reload"] }))?;
            }
        }
        for (cmd, user) in self.desired.triggers(&self.host, &changed_paths) {
            println!(":: Running {cmd}");
            run(&mut command(!user, "bash", &["-c", &cmd]))?;
        }
        Ok(())
    }
}

fn record(host: &Host, file: Option<&Placement>, previous: Option<&Record>, kept: bool) -> Result<Option<Record>> {
    let Some(file) = file else { return Ok(None) };
    let target = &file.target;
    let module = file.module.clone();
    if target.starts_with(&host.home) {
        return Ok(files::linked(target, &file.source).then_some(Record::Link { module }));
    }
    let (size, mtime) = match target.symlink_metadata() {
        Ok(meta) => (Some(meta.size()), Some(meta.mtime())),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (None, None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let original = match previous {
        Some(Record::Copy { original, .. }) if !kept => *original,
        _ => Some(kept),
    };
    Ok(Some(Record::Copy { module, sha: files::hash(&file.source)?, size, mtime, mode: Some(effective_mode(file)?), original }))
}

fn original(target: &Path) -> PathBuf {
    Path::new(ORIGINALS).join(target.strip_prefix("/").unwrap())
}

fn root_sh(script: &str, args: &[&std::ffi::OsStr]) -> Result<String> {
    let out = command(true, "sh", &["-eu", "-c", script, "_"]).args(args).output().context("running sudo sh")?;
    ensure!(out.status.success(), "sudo sh failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn set_mode(target: &Path, mode: u32) -> Result<()> {
    let mode = format!("{mode:o}");
    root_sh(r#"chown root:root -- "$2"; chmod "$1" -- "$2""#, &[mode.as_ref(), target.as_os_str()])?;
    Ok(())
}

/// Copies `source` to `target` as root with `mode`, returning true if content changed.
fn root_copy(source: &Path, target: &Path, mode: u32) -> Result<bool> {
    let mode = format!("{mode:o}");
    let out = root_sh(
        r#"if [ ! -L "$2" ] && [ -f "$2" ] && cmp -s -- "$1" "$2"; then
               chown root:root -- "$2"; chmod "$3" -- "$2"; echo same
           else
               install -DT -m "$3" -o root -g root -- "$1" "$2"; echo changed
           fi"#,
        &[source.as_os_str(), target.as_os_str(), mode.as_ref()],
    )?;
    Ok(out != "same")
}

/// Backs up `target` into `ORIGINALS` if it exists (regular file or symlink).
fn keep_original(target: &Path) -> Result<bool> {
    let old = original(target);
    let out = root_sh(
        r#"if [ ! -e "$1" ] && [ ! -L "$1" ]; then echo absent; exit 0; fi
           if [ ! -e "$2" ] && [ ! -L "$2" ]; then
               install -d -m 700 -- "$3"
               mkdir -p -- "$(dirname -- "$2")"
               cp -aT -- "$1" "$2"
           fi
           echo kept"#,
        &[target.as_os_str(), old.as_os_str(), ORIGINALS.as_ref()],
    )?;
    Ok(out == "kept")
}

fn root_restore(target: &Path) -> Result<()> {
    let old = original(target);
    let out = root_sh(
        r#"if [ ! -e "$1" ] && [ ! -L "$1" ]; then echo missing; exit 0; fi
           mkdir -p -- "$(dirname -- "$2")"
           mv -fT -- "$1" "$2"
           echo ok"#,
        &[old.as_os_str(), target.as_os_str()],
    )?;
    ensure!(out == "ok", "missing original {}. Left {} untouched", old.display(), target.display());
    Ok(())
}

fn restore_from_package(machine: &Machine, target: &Path, action: &FileAction) -> Result<()> {
    if let Some(pkg) = machine.owner(target) {
        if let Some(archive) = machine.archive(&pkg) {
            run(command(true, "tar", &["-xpf"]).arg(archive).args(["-C", "/", "--no-wildcards", "--no-recursion", "--"]).arg(target.strip_prefix("/")?))?;
        } else {
            println!("  {} is now owned by {pkg}, archive unavailable. Leaving it in place.", target.display());
        }
    } else if matches!(action, FileAction::Delete) {
        run(command(true, "rm", &["-f", "--"]).arg(target))?;
    }
    Ok(())
}
