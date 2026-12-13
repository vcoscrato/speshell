//! Read pacman's databases through libalpm. Leave transactions and prompts to
//! the package manager so the same AUR helper works inside and outside the shell.
use alpm::{Alpm, PackageReason};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeSet,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) struct Machine {
    pub db: Alpm,
    pub caches: Vec<String>,
}

impl Machine {
    pub fn open() -> Result<Self> {
        let config = alpm_utils::config::Config::new()?;
        Ok(Self { db: alpm_utils::alpm_with_conf(&config)?, caches: config.cache_dir })
    }

    pub fn explicit(&self) -> BTreeSet<String> {
        self.db.localdb().pkgs().into_iter().filter(|p| p.reason() == PackageReason::Explicit).map(|p| p.name().to_owned()).collect()
    }

    pub fn provider(&self, name: &str) -> Option<String> {
        let db = self.db.localdb();
        db.pkg(name).ok().or_else(|| db.pkgs().find_satisfier(name)).map(|p| p.name().to_owned())
    }

    pub fn owner(&self, target: &Path) -> Option<String> {
        let name = target.strip_prefix("/").ok()?.as_os_str().as_encoded_bytes();
        self.db.localdb().pkgs().into_iter().find(|p| p.files().contains(name).is_some()).map(|p| p.name().to_owned())
    }

    pub fn archive(&self, name: &str) -> Option<PathBuf> {
        let pkg = self.db.localdb().pkg(name).ok()?;
        let stem = format!("{}-{}-{}.pkg.tar", name, pkg.version(), pkg.arch()?);
        for dir in &self.caches {
            for ext in [".zst", ".xz", ".gz", ".bz2", ""] {
                let path = Path::new(dir).join(format!("{stem}{ext}"));
                if path.is_file() {
                    return Some(path);
                }
            }
        }
        None
    }
}

pub fn command(root: bool, exe: &str, args: &[&str]) -> Command {
    let mut cmd = if root {
        let mut c = Command::new("sudo");
        c.arg(exe);
        c
    } else {
        Command::new(exe)
    };
    cmd.args(args);
    cmd
}

pub fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?} failed ({status})");
    Ok(())
}

pub fn packages(args: &[&str]) -> Result<()> {
    for tool in ["paru", "yay"] {
        if env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .any(|dir| fs::metadata(dir.join(tool)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
        {
            return run(Command::new(tool).args(args));
        }
    }
    run(&mut command(true, "pacman", args))
}

pub fn unit_states(user: bool, units: &[&str]) -> Result<Vec<String>> {
    if units.is_empty() {
        return Ok(vec![]);
    }
    let mut cmd = Command::new("systemctl");
    if user {
        cmd.arg("--user");
    }
    // A disabled or missing unit also gives a nonzero exit status.
    let out = cmd.args(["is-enabled", "--"]).args(units).output()?;
    let states: Vec<_> = String::from_utf8(out.stdout)?.split_whitespace().map(str::to_owned).collect();
    ensure!(states.len() == units.len(), "systemctl is-enabled failed ({}) {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    Ok(states)
}
