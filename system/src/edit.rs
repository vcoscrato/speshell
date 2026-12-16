use crate::{
    Config, Host,
    config::{package, split_comment, visit},
    files,
    machine::Machine,
};
use anyhow::{Context, Result, ensure};
use indexmap::IndexSet;
use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn names(args: &[String]) -> Result<IndexSet<&str>> {
    ensure!(!args.is_empty(), "expected a package name");
    args.iter()
        .map(|s| {
            ensure!(package(s), "invalid package name '{s}'");
            Ok(s.as_str())
        })
        .collect()
}

fn edit(path: &Path, f: impl FnOnce(&mut Vec<String>)) -> Result<()> {
    let mut lines = fs::read_to_string(path)?.lines().map(str::to_owned).collect();
    f(&mut lines);
    files::replace(path, lines.into_iter().map(|s| s + "\n").collect::<String>().as_bytes())
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

impl Host {
    fn module_path(&self, id: &str) -> PathBuf {
        self.config.join(format!("{id}.conf"))
    }

    pub fn init(&self) -> Result<usize> {
        ensure!(Config::read(self)?.active.is_empty(), "this machine already has a module");
        let path = self.module_path(&self.name);
        ensure!(!path.is_symlink() && !path.try_exists()?, "{} already exists", self.show(&path));
        let packages = Machine::open()?.explicit();
        let len = packages.len();
        let content = packages.into_iter().map(|s| s + "\n").collect::<String>();
        files::write(&path, content.as_bytes(), 0o644)?;
        Ok(len)
    }

    pub fn add(&self, id: &str, args: &[String]) -> Result<()> {
        let cfg = Config::read(self)?;
        let module = cfg.modules.get(id).with_context(|| format!("no such module {id}"))?;
        let packages = names(args)?;
        for name in &packages {
            ensure!(!module.packages.iter().any(|s| s == name), "{id} already has {name}");
        }
        edit(&self.module_path(id), |lines| {
            let at = lines.iter().rposition(|s| package(split_comment(s).0)).map_or(0, |i| i + 1);
            lines.splice(at..at, packages.into_iter().map(str::to_owned));
        })
    }

    pub fn remove(&self, args: &[String]) -> Result<()> {
        let cfg = Config::read(self)?;
        let wanted = names(args)?;
        for name in &wanted {
            ensure!(cfg.modules.values().any(|m| m.packages.iter().any(|p| p == name)), "no module declares {name}");
        }
        for (id, m) in cfg.modules {
            if m.packages.iter().any(|p| wanted.contains(p.as_str())) {
                edit(&self.module_path(&id), |lines| lines.retain(|s| !wanted.contains(split_comment(s).0)))?;
            }
        }
        Ok(())
    }

    pub fn switch(&self, id: &str, on: bool) -> Result<()> {
        let cfg = Config::load(self)?;
        let machine = cfg.machine(self)?;
        ensure!(cfg.modules.contains_key(id), "no such module {id}");
        ensure!(id != machine, "{id} is this machine");
        if cfg.active.iter().any(|s| s == id) == on {
            return Ok(());
        }
        if on {
            visit(id, &cfg.modules, &mut vec![machine], &mut Vec::new())?;
        } else {
            for m in cfg.active.iter().filter(|s| *s != machine) {
                ensure!(!cfg.modules[m].uses.iter().any(|(n, _)| n == id), "{id} comes with {m}");
            }
        }
        edit(&self.module_path(machine), |lines| {
            let last = lines.iter().rposition(|s| split_comment(s).0.split_whitespace().next() == Some("use"));
            if on && last.is_none() {
                if lines.first().is_some_and(|s| !s.is_empty()) {
                    lines.insert(0, String::new());
                }
                lines.insert(0, format!("use {id}"));
                return;
            }
            for i in (0..lines.len()).rev() {
                let (body, comment) = split_comment(&lines[i]);
                let mut words = body.split_whitespace();
                if words.next() != Some("use") {
                    continue;
                }
                let mut uses: Vec<_> = words.filter(|v| *v != id).collect();
                if on && Some(i) == last {
                    uses.push(id);
                }
                if uses.is_empty() {
                    lines.remove(i);
                } else {
                    let suffix = if comment.is_empty() { String::new() } else { format!("  # {comment}") };
                    lines[i] = format!("use {}{suffix}", uses.join(" "));
                }
            }
        })
    }

    pub fn home_file(&self, path: &str, adopt: bool) -> Result<()> {
        let cfg = Config::load(self)?;
        let raw = match path.strip_prefix("~/") {
            Some(p) => self.home.join(p),
            None => std::path::absolute(path)?,
        };
        let target = normalize(&raw);
        let source = &cfg
            .active
            .iter()
            .flat_map(|id| &cfg.modules[id].files)
            .find(|p| p.target == target && target.starts_with(&self.home))
            .with_context(|| format!("no active module links {path}"))?
            .source;
        ensure!(!target.is_symlink() && target.is_file() && !files::linked(&target, source), "{path} is not a separate home file");
        if adopt {
            files::replace(source, &fs::read(&target)?)?;
        } else {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let backup = self.data.join("replaced").join(stamp.to_string()).join(target.strip_prefix(&self.home)?);
            fs::create_dir_all(backup.parent().unwrap())?;
            fs::copy(&target, &backup)?;
            println!("Kept the replaced file as {}", self.show(&backup));
        }
        files::link(source, &target)
    }
}
