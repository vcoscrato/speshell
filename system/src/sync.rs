//! Send and receive the configuration through the Git repository that holds it. A clash is
//! found before any file changes, since the desktop reads these files live.
use crate::Host;
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What a sync would do, for a preview.
pub struct Sync {
    root: PathBuf,
    /// The directory of the modules, as it is configured.
    config: PathBuf,
    computer: String,
    pub sending: Vec<String>,
    pub receiving: Vec<String>,
    /// The paths of `receiving`.
    received: Vec<PathBuf>,
    level: bool,
}

impl Host {
    /// Ask the remote what is new. Changes none of the files.
    pub fn sync(&self) -> Result<Sync> {
        let dir = self.config.parent().context("no configuration directory")?;
        let shown = self.show(dir);
        let root = git(dir, &["rev-parse", "--show-toplevel"]).with_context(|| format!("{shown} is not in a Git repository"))?;
        let root = PathBuf::from(root.trim_end());
        git(&root, &["rev-parse", "@{upstream}"]).with_context(|| format!("the Git branch of {shown} follows no remote one"))?;
        for unfinished in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"] {
            let path = git(&root, &["rev-parse", "--git-path", unfinished])?;
            ensure!(!root.join(path.trim_end()).exists(), "finish or abort what Git is in the middle of in {}", self.show(&root));
        }
        show(&root, &["fetch", "--quiet"]).context("could not reach the remote. Nothing was changed")?;
        let base = git(&root, &["merge-base", "HEAD", "@{upstream}"])?;
        let base = base.trim_end();
        let compare = |with: &[&str]| git(&root, &[&["diff", "--name-status", "--no-renames", "-z", base], with].concat());
        let mut sending: Vec<_> = changes(&compare(&[])?).map(|(_, shown)| shown).collect();
        let new = git(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        sending.extend(new.split_terminator('\0').map(|path| format!("{path} (new)")));
        let (received, receiving) = changes(&compare(&["@{upstream}"])?).map(|(path, shown)| (root.join(path), shown)).unzip();
        let level = sending.is_empty() && git(&root, &["rev-parse", "HEAD"])? == git(&root, &["rev-parse", "@{upstream}"])?;
        Ok(Sync { root, config: self.config.clone(), computer: self.name.clone(), sending, receiving, received, level })
    }
}

impl Sync {
    /// Whether both sides already have the same.
    pub fn is_empty(&self) -> bool {
        self.level
    }

    /// Whether it brought changes to the modules, which only an apply puts in place.
    pub fn needs_apply(&self) -> bool {
        // Their directory itself may have come or gone with it, or be a link to another now.
        let named = || Some(self.config.parent()?.canonicalize().ok()?.join(self.config.file_name()?));
        let modules = [named(), self.config.canonicalize().ok()];
        modules.iter().flatten().any(|modules| self.received.iter().any(|path| path.starts_with(modules)))
    }

    /// Commit, merge and push.
    pub fn run(&self) -> Result<()> {
        let root = &self.root;
        show(root, &["add", "--all"])?;
        let staged = git(root, &["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
        if !staged.is_empty() {
            let names: Vec<_> = staged.split_terminator('\0').map(|path| path.rsplit('/').next().unwrap_or(path)).collect();
            let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
            let message = format!("{}: {}{more}", self.computer, names[..names.len().min(3)].join(", "));
            show(root, &["commit", "--quiet", "-m", &message])?;
        }
        let merge = output(root, &["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", "HEAD", "@{upstream}"])?;
        match merge.status.code() {
            Some(0) => {}
            Some(1) => {
                let listed = String::from_utf8_lossy(&merge.stdout).into_owned();
                let files: Vec<_> = listed.split_terminator('\0').skip(1).collect();
                bail!(
                    "both computers changed the same part of {}. Your changes are committed here, and nothing was sent or received. Run git pull --no-rebase in {} to settle it, then sync again",
                    files.join(", "),
                    root.display()
                );
            }
            _ => bail!("git merge-tree: {}", String::from_utf8_lossy(&merge.stderr).trim()),
        }
        git(root, &["merge", "--quiet", "--ff", "--no-edit", "@{upstream}"])?;
        if git(root, &["rev-list", "--count", "@{upstream}..HEAD"])?.trim_end() != "0" {
            show(root, &["push", "--quiet"]).context("your changes are committed here but were not sent. Sync again to retry")?;
        }
        Ok(())
    }
}

/// The paths of `git diff --name-status -z`, and how to show each: with whether it is new or gone.
fn changes(listed: &str) -> impl Iterator<Item = (&str, String)> {
    let mut fields = listed.split_terminator('\0');
    std::iter::from_fn(move || {
        let (status, path) = (fields.next()?, fields.next()?);
        let note = match status {
            "A" => " (new)",
            "D" => " (deleted)",
            _ => "",
        };
        Some((path, format!("{path}{note}")))
    })
}

fn output(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    Command::new("git").arg("-C").arg(dir).args(args).output().context("starting git")
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = output(dir, args)?;
    ensure!(out.status.success(), "git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Run Git in the terminal, where it can ask for a password and say what went wrong.
fn show(dir: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git").arg("-C").arg(dir).args(args).stdout(Stdio::inherit()).status().context("starting git")?;
    ensure!(status.success(), "git {} failed", args[0]);
    Ok(())
}
