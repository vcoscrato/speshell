//! Plan an Arch machine from its hostname module. Planning never invokes sudo.
mod apply;
mod config;
mod edit;
mod files;
mod machine;
mod plan;
mod sync;

use anyhow::{Context, Result, ensure};
use nix::unistd::{Uid, User, gethostname};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

pub use config::Config;
pub use plan::Plan;
pub use sync::Sync;

/// The existing XDG paths are shared with installations of the original manager.
#[derive(Clone, Debug)]
pub struct Host {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub name: String,
    pub user: String,
}

impl Host {
    pub fn current() -> Result<Self> {
        let uid = Uid::current();
        ensure!(!uid.is_root(), "run as your user. Only operations that need root use sudo");
        let user = User::from_uid(uid)?.context("no account for this user")?;
        let home = env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or(user.dir);
        ensure!(home.is_absolute() && home != Path::new("/"), "invalid home directory");
        let xdg = |key, default| env::var_os(key).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(default)).join("speshell/system");
        Ok(Self {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            home,
            name: gethostname()?.to_string_lossy().to_lowercase(),
            user: user.name,
        })
    }

    pub fn show(&self, path: &Path) -> String {
        path.strip_prefix(&self.home).map_or_else(|_| path.display().to_string(), |p| format!("~/{}", p.display()))
    }

    pub fn plan(&self, remove: &[String]) -> Result<Plan> {
        let config = Config::load(self)?;
        let state = State::read(self)?;
        Plan::build(self, config, state, &machine::Machine::open()?, remove)
    }

    /// Serialize mutating commands using the same lock as older installations.
    pub fn lock(&self) -> Result<fs::File> {
        fs::create_dir_all(&self.data)?;
        let lock = fs::File::options().create(true).append(true).open(self.data.join("lock"))?;
        lock.try_lock().context("another apply or update is running")?;
        Ok(lock)
    }

    pub fn upgrade(&self) -> Result<()> {
        Config::load(self)?;
        State::read(self)?;
        machine::packages(&["-Syu"])
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    packages: Vec<String>,
    services: Vec<String>,
    groups: Vec<String>,
    linger: bool,
    files: BTreeMap<PathBuf, Record>,
    ran: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Record {
    Link {
        module: String,
    },
    Copy {
        module: String,
        sha: String,
        size: Option<u64>,
        mtime: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
        // Missing means the old manager never recorded whether an original existed.
        #[serde(skip_serializing_if = "Option::is_none")]
        original: Option<bool>,
    },
}

impl State {
    fn read(host: &Host) -> Result<Self> {
        let path = host.data.join("state.json");
        let bytes = match fs::read(&path) {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).context(path.display().to_string()),
        };
        let json: serde_json::Value = serde_json::from_slice(&bytes).with_context(|| host.show(&path))?;
        ensure!(json.is_object(), "{} is not a JSON object", host.show(&path));
        let state: Self = serde_json::from_value(json).with_context(|| host.show(&path))?;
        for (target, record) in &state.files {
            ensure!(
                files::valid_target(target) && target.starts_with(&host.home) == matches!(record, Record::Link { .. }),
                "invalid recorded target {}",
                target.display()
            );
        }
        Ok(state)
    }

    fn save(&self, host: &Host) -> Result<()> {
        let text = serde_json::to_string_pretty(self)? + "\n";
        files::write(&host.data.join("state.json"), text.as_bytes(), 0o600)
    }
}

#[cfg(test)]
mod tests;
