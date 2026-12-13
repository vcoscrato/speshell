use crate::{
    Change, FileAction, Host, Plan, Record,
    config::Placement,
    files,
    machine::{Machine, command, packages, run},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

impl Plan {
    /// Apply the preview and journal completed files and commands. Hold the
    /// guard from [Host::lock] from before planning through the end of apply.
    pub fn apply(mut self) -> Result<()> {
        if self.changes.is_empty() {
            return Ok(());
        }
        self.apply_packages()?;
        self.apply_units(false)?;
        self.apply_groups(false)?;
        self.retire_packages()?;
        self.place_files()?;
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

    fn retire_packages(&mut self) -> Result<()> {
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
        let mut remove = Vec::new();
        for item in &self.changes {
            if let Change::Remove(name) | Change::Demote(name, _) = item
                && explicit.contains(name)
                && !wanted.contains(name)
            {
                if matches!(item, Change::Demote(..)) || !machine.db.localdb().pkg(name.as_str())?.required_by().is_empty() {
                    demote.push(name);
                } else {
                    remove.push(name);
                }
            }
        }
        if !demote.is_empty() {
            run(command(true, "pacman", &["-D", "--asdeps", "--"]).args(demote))?;
        }
        if !remove.is_empty() {
            run(command(true, "pacman", &["-Rns", "--"]).args(remove))?;
        }
        self.state.packages = wanted.into_iter().collect();
        self.state.save(&self.host)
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
                    run(&mut command(true, "loginctl", &[if on { "enable-linger" } else { "disable-linger" }, &self.host.user]))?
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

    fn place_files(&mut self) -> Result<()> {
        use FileAction::*;
        let mut changes = Vec::new();
        for step in &self.changes {
            let Change::File { target, action, keep, changed } = step else { continue };
            println!("  {}", step.describe(&self.host));
            let file = self.desired.files.get(target);
            let mut changed = *changed;
            let kept = *keep && keep_original(target)?;
            match action {
                Link => files::link(&file.unwrap().source, target)?,
                Copy(mode) => {
                    let source = &file.unwrap().source;
                    if command(true, "cmp", &["-s", "--"]).arg(source).arg(target).status()?.success() {
                        set_mode(target, *mode)?;
                        changed = false;
                    } else {
                        run(command(true, "install", &["-DT", "-m", &format!("{mode:o}"), "-o", "root", "-g", "root", "--"]).arg(source).arg(target))?;
                    }
                }
                Mode(mode) => set_mode(target, *mode)?,
                Unlink => {
                    if files::managed(target, &self.host.config) {
                        fs::remove_file(target)?;
                    }
                }
                Delete | Reinstate(_) => restore_from_package(target, action)?,
                Restore => {
                    let old = original(target);
                    ensure!(exists(&old)?, "missing original {}. Left {} untouched", old.display(), target.display());
                    run(command(true, "mkdir", &["-p", "--"]).arg(target.parent().unwrap()))?;
                    run(command(true, "mv", &["-fT", "--"]).arg(old).arg(target))?;
                }
                Keep | Forget(_) => {}
            }
            if changed {
                changes.push(target.clone());
            }
            let previous = self.state.files.remove(target);
            if let Some(record) = record(&self.host, file, previous.as_ref(), kept)? {
                self.state.files.insert(target.clone(), record);
            }
            self.state.save(&self.host)?;
        }
        // Include files that were already correct and drop links the user took over.
        let mut records = std::collections::BTreeMap::new();
        for (target, file) in &self.desired.files {
            if let Some(r) = record(&self.host, Some(file), self.state.files.get(target), false)? {
                records.insert(target.clone(), r);
            }
        }
        self.state.files = records;
        self.state.save(&self.host)?;
        for user in [false, true] {
            if changes.iter().any(|p| p.starts_with(&self.host.home) == user && p.iter().any(|c| c == "systemd")) {
                run(&mut command(!user, "systemctl", if user { &["--user", "daemon-reload"] } else { &["daemon-reload"] }))?;
            }
        }
        for (cmd, user) in self.desired.triggers(&self.host, &changes) {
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
    let (size, mtime) = match target.metadata() {
        Ok(meta) => (Some(meta.size()), Some(meta.mtime())),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (None, None),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let original = match previous {
        Some(Record::Copy { original, .. }) if !kept => *original,
        _ => Some(kept),
    };
    Ok(Some(Record::Copy { module, sha: files::hash(&file.source)?, size, mtime, original }))
}

fn set_mode(target: &Path, mode: u32) -> Result<()> {
    run(command(true, "chown", &["root:root", "--"]).arg(target))?;
    run(command(true, "chmod", &[&format!("{mode:o}"), "--"]).arg(target))
}

const ORIGINALS: &str = "/var/lib/speshell/system/originals";
fn original(target: &Path) -> PathBuf {
    Path::new(ORIGINALS).join(target.strip_prefix("/").unwrap())
}
fn exists(path: &Path) -> Result<bool> {
    let status = command(true, "test", &["-e"]).arg(path).args(["-o", "-L"]).arg(path).status()?;
    ensure!(matches!(status.code(), Some(0 | 1)), "cannot check {}", path.display());
    Ok(status.success())
}

fn keep_original(target: &Path) -> Result<bool> {
    if !exists(target)? {
        return Ok(false);
    }
    let old = original(target);
    if !exists(&old)? {
        run(&mut command(true, "install", &["-d", "-m", "700", "--", ORIGINALS]))?;
        run(command(true, "mkdir", &["-p", "--"]).arg(old.parent().unwrap()))?;
        run(command(true, "cp", &["-aT", "--"]).arg(target).arg(old))?;
    }
    Ok(true)
}

fn restore_from_package(target: &Path, action: &FileAction) -> Result<()> {
    // An install earlier in this apply may have changed package ownership.
    let machine = Machine::open()?;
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
