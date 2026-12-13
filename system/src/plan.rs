use crate::{
    Config, Host, Record, State,
    config::Placement,
    files,
    machine::{self, Machine},
};
use anyhow::{Context, Result, ensure};
use indexmap::{IndexMap, IndexSet};
use nix::unistd::Group;
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, PartialEq, Eq)]
pub enum FileAction {
    Link,
    Unlink,
    Keep,
    Copy(u32),
    Mode(u32),
    Delete,
    Restore,
    Reinstate(String),
    Forget(Option<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Unit { unit: String, user: bool, enable: bool },
    Group { group: String, join: bool },
    Linger(bool),
    Install(String),
    Explicit(String),
    Demote(String, Vec<String>),
    Remove(String),
    File { target: PathBuf, action: FileAction, keep: bool, changed: bool },
    Trigger { command: String, user: bool },
    Run { command: String, module: String },
}

impl Change {
    pub fn destructive(&self) -> bool {
        matches!(
            self,
            Self::Unit { enable: false, .. }
                | Self::Group { join: false, .. }
                | Self::Linger(false)
                | Self::Remove(_)
                | Self::Demote(..)
                | Self::File { action: FileAction::Unlink | FileAction::Delete | FileAction::Restore | FileAction::Reinstate(_), .. }
        )
    }

    pub fn describe(&self, host: &Host) -> String {
        use FileAction::*;
        match self {
            Self::Unit { unit, user, enable } => format!("{} {unit}{}", if *enable { "Enable" } else { "Disable" }, if *user { " for you" } else { "" }),
            Self::Group { group, join } => format!("{} the {group} group", if *join { "Join" } else { "Leave" }),
            Self::Linger(true) => "Start your services at boot".into(),
            Self::Linger(false) => "Stop starting your services at boot".into(),
            Self::Install(p) => format!("Install {p}"),
            Self::Explicit(p) => format!("Mark {p} as explicitly installed"),
            Self::Demote(p, deps) => format!("Keep {p} as a dependency of {}", deps.join(", ")),
            Self::Remove(p) => format!("Remove {p}"),
            Self::File { target, action, keep, .. } => {
                let p = host.show(target);
                let suffix = if *keep { ", keeping the original" } else { "" };
                match action {
                    Link => format!("Link {p}"),
                    Unlink => format!("Unlink {p}"),
                    Copy(_) => format!("Copy {p}{suffix}"),
                    Mode(mode) => format!("Set {p} to mode {mode:o}, owned by root{suffix}"),
                    Keep => format!("Keep the original of {p}"),
                    Delete => format!("Delete {p}"),
                    Restore => format!("Put back the original of {p}"),
                    Reinstate(pkg) => format!("Restore {p} from {pkg}"),
                    Forget(Some(pkg)) => format!("Leave {p} as it is because {pkg} isn't cached"),
                    Forget(None) => format!("Leave {p} as it is because its history is unknown"),
                }
            }
            Self::Trigger { command, .. } | Self::Run { command, .. } => format!("Run {command}"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Desired {
    pub packages: IndexSet<String>,
    pub units: IndexSet<(bool, String)>,
    pub groups: IndexSet<String>,
    pub linger: bool,
    pub files: IndexMap<PathBuf, Placement>,
    pub hooks: Vec<(glob::Pattern, String)>,
    pub runs: IndexMap<String, String>,
}

impl Desired {
    fn collect(config: Config, host: &Host) -> Result<Self> {
        let mut desired = Self::default();
        for id in config.active {
            let m = &config.modules[&id];
            desired.packages.extend(m.packages.iter().cloned());
            desired.units.extend(m.services.iter().cloned());
            desired.groups.extend(m.groups.iter().cloned());
            desired.linger |= m.linger;
            desired.hooks.extend(m.triggers.iter().cloned());
            for file in &m.files {
                if let Some(old) = desired.files.insert(file.target.clone(), file.clone()) {
                    anyhow::bail!("{id}.conf:{}: {} is placed by {} too", file.line, host.show(&file.target), old.module);
                }
            }
            for cmd in &m.runs {
                desired.runs.entry(cmd.clone()).or_insert_with(|| id.clone());
            }
        }
        Ok(desired)
    }

    pub fn triggers(&self, host: &Host, paths: &[PathBuf]) -> IndexMap<String, bool> {
        let mut result = IndexMap::new();
        for path in paths {
            let shown = host.show(path);
            for (pattern, cmd) in &self.hooks {
                if pattern.matches(&shown) {
                    result.entry(cmd.clone()).or_insert_with(|| !pattern.as_str().starts_with('/'));
                }
            }
        }
        result
    }
}

/// A read-only preview. Applying it requires the machine lock and a separate confirmation.
pub struct Plan {
    pub(crate) host: Host,
    pub(crate) desired: Desired,
    pub(crate) state: State,
    pub(crate) changes: Vec<Change>,
    pub(crate) drift: Vec<String>,
    pub(crate) undeclared: Vec<String>,
}

impl Plan {
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }
    pub fn drift(&self) -> &[String] {
        &self.drift
    }
    pub fn undeclared(&self) -> &[String] {
        &self.undeclared
    }
    pub fn destructive(&self) -> bool {
        self.changes.iter().any(Change::destructive)
    }

    pub(crate) fn build(host: &Host, config: Config, state: State, machine: &Machine, remove: &[String]) -> Result<Self> {
        let desired = Desired::collect(config, host)?;
        let mut plan = Self { host: host.clone(), desired, state, changes: vec![], drift: vec![], undeclared: vec![] };
        let retire = plan.packages(machine, remove)?;
        plan.units(false)?;
        plan.membership(false)?;
        plan.changes.extend(retire);
        plan.files(machine)?;
        plan.membership(true)?;
        plan.units(true)?;
        for (command, module) in &plan.desired.runs {
            if !plan.state.ran.contains(command) {
                plan.changes.push(Change::Run { command: command.clone(), module: module.clone() });
            }
        }
        Ok(plan)
    }

    // The preview follows apply order. Disable obsolete services before the
    // transaction that removes their packages.
    fn packages(&mut self, m: &Machine, remove: &[String]) -> Result<Vec<Change>> {
        let mut retire = Vec::new();
        let explicit = m.explicit();
        let mut providers = IndexSet::new();
        for name in &self.desired.packages {
            if let Some(have) = m.provider(name) {
                if providers.insert(have.clone()) && !explicit.contains(&have) {
                    retire.push(Change::Explicit(have));
                }
            } else {
                ensure!(m.db.localdb().group(name.as_str()).is_err(), "{name} is a group, list its packages individually");
                self.changes.push(Change::Install(name.clone()));
            }
        }
        for name in remove {
            ensure!(explicit.contains(name), "{name} is not explicitly installed");
            ensure!(!providers.contains(name) && !self.desired.packages.contains(name), "a module still requires {name}");
        }
        for name in explicit {
            if providers.contains(&name) {
                continue;
            }
            if !self.state.packages.contains(&name) && !remove.contains(&name) {
                self.undeclared.push(name);
                continue;
            }
            let required = m.db.localdb().pkg(name.as_str())?.required_by().into_iter().collect::<Vec<_>>();
            retire.push(if required.is_empty() { Change::Remove(name) } else { Change::Demote(name, required) });
        }
        retire.sort_by_key(|step| matches!(step, Change::Remove(_)));
        Ok(retire)
    }

    fn units(&mut self, enable: bool) -> Result<()> {
        for user in [false, true] {
            let scope = if user { "user " } else { "system " };
            let units: Vec<_> = if enable {
                self.desired.units.iter().filter(|(u, _)| *u == user).map(|(_, s)| s.as_str()).collect()
            } else {
                self.state.services.iter().filter_map(|s| s.strip_prefix(scope)).filter(|v| !self.desired.units.contains(&(user, (*v).to_owned()))).collect()
            };
            for (unit, word) in units.iter().zip(machine::unit_states(user, &units)?) {
                let enabled = matches!(word.as_str(), "enabled" | "enabled-runtime");
                if enabled != enable && !(enable && matches!(word.as_str(), "static" | "indirect" | "generated" | "alias")) {
                    self.changes.push(Change::Unit { unit: unit.to_string(), user, enable });
                }
            }
        }
        Ok(())
    }

    fn membership(&mut self, join: bool) -> Result<()> {
        let groups: Vec<_> =
            if join { self.desired.groups.iter().collect() } else { self.state.groups.iter().filter(|s| !self.desired.groups.contains(*s)).collect() };
        for group in groups {
            if Group::from_name(group)?.is_some_and(|g| g.mem.contains(&self.host.user)) != join {
                self.changes.push(Change::Group { group: group.clone(), join });
            }
        }
        if self.desired.linger == join && (join || self.state.linger) && Path::new("/var/lib/systemd/linger").join(&self.host.user).try_exists()? != join {
            self.changes.push(Change::Linger(join));
        }
        Ok(())
    }

    fn files(&mut self, m: &Machine) -> Result<()> {
        use FileAction::*;
        let mut changed = Vec::new();
        for (target, file) in &self.desired.files {
            let result = if target.starts_with(&self.host.home) {
                if files::linked(target, &file.source) {
                    continue;
                }
                let same = target.is_file() && files::hash(target).ok() == Some(files::hash(&file.source)?);
                if target.try_exists()? && !files::managed(target, &self.host.config) && (target.is_symlink() || !same) {
                    let why = if target.is_file() && !target.is_symlink() { "differs, adopt or restore it" } else { "is in the way" };
                    self.drift.push(format!("{} {why} (module {})", self.host.show(target), file.module));
                    continue;
                }
                Some((Link, false, !same))
            } else {
                root_action(file, self.state.files.get(target))?
            };
            if let Some((action, keep, changes)) = result {
                if changes {
                    changed.push(target.clone());
                }
                self.changes.push(Change::File { target: target.clone(), action, keep, changed: changes });
            }
        }
        for (target, record) in &self.state.files {
            if self.desired.files.contains_key(target) {
                continue;
            }
            let action = match record {
                Record::Link { .. } if files::managed(target, &self.host.config) => Unlink,
                Record::Link { .. } => continue,
                Record::Copy { original: Some(true), .. } => Restore,
                Record::Copy { original, .. } => match m.owner(target) {
                    Some(pkg) if m.archive(&pkg).is_some() => Reinstate(pkg),
                    owner @ Some(_) => Forget(owner),
                    None if original.is_none() => Forget(None),
                    None if target.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => continue,
                    None => Delete,
                },
            };
            let changes = !matches!(action, Forget(_));
            if changes {
                changed.push(target.clone());
            }
            self.changes.push(Change::File { target: target.clone(), action, keep: false, changed: changes });
        }
        for (command, user) in self.desired.triggers(&self.host, &changed) {
            self.changes.push(Change::Trigger { command, user });
        }
        Ok(())
    }
}

fn root_action(file: &Placement, previous: Option<&Record>) -> Result<Option<(FileAction, bool, bool)>> {
    let target = &file.target;
    let sudoers = target == Path::new("/etc/sudoers") || target.starts_with("/etc/sudoers.d");
    let mode = file.mode.unwrap_or(if sudoers {
        0o440
    } else if file.source.metadata()?.mode() & 0o111 != 0 {
        0o755
    } else {
        0o644
    });
    let (meta, hidden) = match target.metadata() {
        Ok(meta) => (Some(meta), false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (None, false),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (None, true),
        Err(e) => return Err(e).with_context(|| target.display().to_string()),
    };
    ensure!(meta.as_ref().is_none_or(|m| m.is_file()), "{} is not a regular file", target.display());
    let keep = previous.is_none() && (hidden || meta.is_some() || target.is_symlink());
    let source = files::hash(&file.source)?;
    let same = if let Ok(actual) = files::hash(target) {
        actual == source
    } else if let Some(Record::Copy { sha, size, mtime, .. }) = previous {
        sha == &source && (hidden || meta.as_ref().is_some_and(|m| Some(m.size()) == *size && Some(m.mtime()) == *mtime))
    } else {
        false
    };
    if !same {
        if sudoers {
            ensure!(
                Command::new("visudo").arg("-cqf").arg(&file.source).status()?.success(),
                "{}.conf:{}: visudo rejects {}",
                file.module,
                file.line,
                file.source.display()
            );
        }
        return Ok(Some((FileAction::Copy(mode), keep, true)));
    }
    if let Some(m) = meta
        && (m.mode() & 0o7777 != mode || m.uid() != 0 || m.gid() != 0)
    {
        return Ok(Some((FileAction::Mode(mode), keep, false)));
    }
    Ok(keep.then_some((FileAction::Keep, true, false)))
}
