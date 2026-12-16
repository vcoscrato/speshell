use crate::{Host, files};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub(crate) struct Placement {
    pub source: PathBuf,
    pub target: PathBuf,
    pub mode: Option<u32>,
    pub module: String,
    pub line: usize,
}

#[derive(Default)]
pub(crate) struct Module {
    pub uses: Vec<(String, usize)>,
    pub packages: Vec<String>,
    pub services: Vec<(bool, String)>,
    pub groups: Vec<String>,
    pub linger: bool,
    pub files: Vec<Placement>,
    pub triggers: Vec<(glob::Pattern, String)>,
    pub runs: Vec<String>,
}

pub struct Config {
    pub(crate) modules: BTreeMap<String, Module>,
    pub(crate) active: Vec<String>,
}

pub(crate) fn package(s: &str) -> bool {
    !matches!(s, "use" | "service" | "user-service" | "group" | "linger" | "run" | "on")
        && s.as_bytes().first().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'@')
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"@._+-".contains(&b))
}

fn name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(crate) fn split_comment(line: &str) -> (&str, &str) {
    let (mut quote, mut space) = (None, true);
    for (i, c) in line.char_indices() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() {
            if c == '#' && space {
                return (line[..i].trim(), line[i + 1..].trim());
            }
            if matches!(c, '\'' | '"') {
                quote = Some(c);
            }
        }
        space = c.is_whitespace();
    }
    (line.trim(), "")
}

impl Config {
    pub fn load(host: &Host) -> Result<Self> {
        let result = Self::read(host)?;
        result.machine(host)?;
        Ok(result)
    }

    pub(crate) fn read(host: &Host) -> Result<Self> {
        let mut modules = BTreeMap::new();
        let mut errors = Vec::new();
        if host.config.try_exists()? {
            for entry in fs::read_dir(&host.config)? {
                let path = entry?.path();
                let Some(id) = path.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_suffix(".conf")).filter(|s| name(s)) else { continue };
                ensure!(path.is_file(), "{} is not a regular file", host.show(&path));
                let mut module = Module::default();
                for (i, line) in fs::read_to_string(&path).with_context(|| host.show(&path))?.lines().enumerate() {
                    let text = split_comment(line).0;
                    if !text.is_empty()
                        && let Err(e) = module.parse(host, id, i + 1, text)
                    {
                        errors.push(format!("{id}.conf:{}: {e:#}", i + 1));
                    }
                }
                modules.insert(id.to_owned(), module);
            }
        }
        for (id, m) in &modules {
            for (item, line) in &m.uses {
                if !modules.contains_key(item) {
                    errors.push(format!("{id}.conf:{line}: there is no {item}.conf"));
                }
            }
        }
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        let matches: Vec<_> = modules.keys().filter(|id| id.eq_ignore_ascii_case(&host.name)).collect();
        ensure!(matches.len() <= 1, "multiple modules match this host: {}", matches.iter().map(|s| format!("{s}.conf")).collect::<Vec<_>>().join(", "));
        let mut active = Vec::new();
        if let Some(&id) = matches.first() {
            visit(id, &modules, &mut Vec::new(), &mut active)?;
        }
        Ok(Self { modules, active })
    }

    pub(crate) fn machine(&self, host: &Host) -> Result<&str> {
        self.active.last().map(String::as_str).with_context(|| format!("missing {}/{}.conf. Run speshell-system init", host.show(&host.config), host.name))
    }
}

pub(crate) fn visit<'a>(id: &'a str, modules: &'a BTreeMap<String, Module>, stack: &mut Vec<&'a str>, order: &mut Vec<String>) -> Result<()> {
    if order.iter().any(|v| v == id) {
        return Ok(());
    }
    ensure!(!stack.contains(&id), "cyclic module reference: {} -> {id}", stack.join(" -> "));
    stack.push(id);
    for (other, _) in &modules[id].uses {
        visit(other, modules, stack, order)?;
    }
    stack.pop();
    order.push(id.to_owned());
    Ok(())
}

impl Module {
    fn parse(&mut self, host: &Host, id: &str, line: usize, text: &str) -> Result<()> {
        if package(text) {
            self.packages.push(text.into());
            return Ok(());
        }
        let (key, value) = text.split_once(char::is_whitespace).map_or((text, ""), |(key, value)| (key, value.trim_start()));
        let args: Vec<_> = value.split_whitespace().collect();
        match (key, args.as_slice()) {
            ("use", [_, ..]) if args.iter().all(|s| name(s)) => self.uses.extend(args.iter().map(|s| (s.to_string(), line))),
            ("run", [_, ..]) => self.runs.push(value.into()),
            ("service" | "user-service", [unit]) if !unit.starts_with('-') => self.services.push((key == "user-service", unit.replace("%u", &host.user))),
            ("group", [group]) if name(group) && !group.starts_with('-') => self.groups.push(group.to_string()),
            ("linger", []) => self.linger = true,
            ("file", [target, rest @ ..]) => self.place(host, id, line, target, rest)?,
            ("on", _) => {
                let (pattern, cmd) = value.split_once(':').context("expected on PATH: COMMAND")?;
                let pattern = pattern.trim();
                ensure!((pattern.starts_with('/') || pattern.starts_with("~/")) && !cmd.trim().is_empty(), "expected on PATH: COMMAND");
                self.triggers.push((glob::Pattern::new(pattern)?, cmd.trim().to_owned()));
            }
            _ => bail!("invalid declaration '{text}'"),
        }
        Ok(())
    }

    fn place(&mut self, host: &Host, id: &str, line: usize, target: &str, rest: &[&str]) -> Result<()> {
        let target = target.trim_end_matches('/');
        let dest = if let Some(tail) = target.strip_prefix("~/") {
            ensure!(!tail.starts_with('/'), "invalid home path");
            host.home.join(tail)
        } else {
            let dest = PathBuf::from(target);
            ensure!(!dest.starts_with(&host.home), "write {} as {}", target, host.show(&dest));
            dest
        };
        ensure!(files::valid_target(&dest) && dest != host.home, "invalid target {target}");
        let mode =
            rest.last().filter(|s| matches!(s.len(), 3 | 4) && s.bytes().all(|b| matches!(b, b'0'..=b'7'))).map(|s| u32::from_str_radix(s, 8)).transpose()?;
        ensure!(mode.is_none() || !target.starts_with("~/"), "home files keep their source mode");
        let file = match &rest[..rest.len() - usize::from(mode.is_some())] {
            [] => target.rsplit('/').next().unwrap().trim_start_matches('.'),
            [one] => *one,
            _ => bail!("expected file PATH [NAME] [MODE]"),
        };
        ensure!(!file.is_empty() && Path::new(file).components().all(|c| matches!(c, std::path::Component::Normal(_))), "invalid module file {file}");
        let source = host.config.join("files").join(id).join(file);
        ensure!(source.try_exists()?, "files/{id} has no {file}");
        let mut entries = Vec::new();
        spread(&source, &mut HashSet::new(), &mut entries)?;
        entries.sort();
        for path in entries {
            let target = if path == source { dest.clone() } else { dest.join(path.strip_prefix(&source)?) };
            ensure!(!self.files.iter().any(|p| p.target == target), "{} is already placed", host.show(&target));
            self.files.push(Placement { source: path, target, mode, module: id.into(), line });
        }
        Ok(())
    }
}

fn spread(path: &Path, seen: &mut HashSet<PathBuf>, files: &mut Vec<PathBuf>) -> Result<()> {
    if path.is_dir() {
        if seen.insert(path.canonicalize()?) {
            let mut entries = fs::read_dir(path)?.map(|e| e.map(|v| v.path())).collect::<std::io::Result<Vec<_>>>()?;
            entries.sort();
            for child in entries {
                spread(&child, seen, files)?;
            }
        }
    } else {
        ensure!(path.is_file(), "{} is not a readable file", path.display());
        files.push(path.to_owned());
    }
    Ok(())
}
