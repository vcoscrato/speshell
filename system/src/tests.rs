//! Use a private libalpm database and scratch XDG directories, including for state
//! records from installations that still use the Python manager.
use super::*;
use crate::{
    config::split_comment,
    machine::Machine,
    plan::{Change, FileAction},
};
use std::{os::unix::fs::symlink, path::Path};
use tempfile::TempDir;

struct Fixture {
    root: TempDir,
    host: Host,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let host = Host { config: home.join("modules"), data: home.join("state"), home, name: "desk".into(), user: "alice".into() };
        let result = Self { root, host };
        result.write("Desk.conf", "use base extra  # a comment\n");
        result.write("base.conf", "");
        result.write("extra.conf", "");
        result.write("../db/local/ALPM_DB_VERSION", "9\n");
        result
    }
    fn write(&self, name: &str, body: &str) -> PathBuf {
        let path = self.host.config.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        path
    }
    fn install(&self, name: &str, reason: u8, attrs: &str) {
        let path = format!("../db/local/{name}-1-1");
        self.write(&format!("{path}/desc"), &format!("%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%ARCH%\nx86_64\n\n%REASON%\n{reason}\n\n{attrs}"));
        self.write(&format!("{path}/files"), "");
    }
    fn plan(&self, state: State, remove: &[&str]) -> Result<Plan> {
        let root = self.root.path();
        let db = alpm::Alpm::new(root.to_str().unwrap(), self.host.home.join("db").to_str().unwrap())?;
        let machine = Machine { db, caches: vec![root.display().to_string()] };
        Plan::build(&self.host, Config::load(&self.host)?, state, &machine, &remove.iter().map(std::string::ToString::to_string).collect::<Vec<_>>())
    }
}

#[test]
fn module_syntax_and_order() {
    let f = Fixture::new();
    f.write("extra.conf", "use nested\n");
    f.write("nested.conf", "");
    f.write("base.conf","git  # package\nfile\nservice sshd\nuser-service theme@%u.path\ngroup docker\nlinger\nfile /etc/x.conf x.conf 600\non /etc/x*: reload x\nrun echo '#'\n");
    f.write("files/base/x.conf", "x");
    let c = Config::load(&f.host).unwrap();
    assert_eq!(c.active, ["base", "nested", "extra", "Desk"]);
    let m = &c.modules["base"];
    assert_eq!(m.packages, ["git", "file"]);
    assert_eq!(m.services, [(false, "sshd".into()), (true, "theme@alice.path".into())]);
    assert!(m.linger);
    assert_eq!(m.groups, ["docker"]);
    assert_eq!(m.files[0].mode, Some(0o600));
    assert_eq!(m.files[0].line, 7);
    assert_eq!(m.triggers[0].1, "reload x");
    assert_eq!(m.runs, ["echo '#'"]);
}

#[test]
fn quoted_hashes_survive() {
    for (s, expected) in
        [("git # yes", ("git", "yes")), ("run sed s#a#b#", ("run sed s#a#b#", "")), ("run echo '# 1' # b", ("run echo '# 1'", "b")), ("# skip", ("", "skip"))]
    {
        assert_eq!(split_comment(s), expected);
    }
}

#[test]
fn reject_missing_modules_cycles_and_duplicate_files() {
    let f = Fixture::new();
    f.write("extra.conf", "use gone\n");
    assert!(Config::load(&f.host).err().unwrap().to_string().contains("extra.conf:1"));
    f.write("extra.conf", "use base\n");
    f.write("base.conf", "use extra\n");
    assert!(Config::load(&f.host).is_err());
    for id in ["base", "extra"] {
        f.write(&format!("{id}.conf"), "file ~/same\n");
        f.write(&format!("files/{id}/same"), "");
    }
    assert!(f.plan(State::default(), &[]).err().unwrap().to_string().contains("extra.conf:1"));
}

#[test]
fn all_line_errors_are_reported_together() {
    let f = Fixture::new();
    f.write("files/base/bashrc", "");
    f.write(
        "base.conf",
        &format!(
            "service a b\nfile ~/.missing\nfile {}/.bashrc\nfile ~/.bashrc 600\nfile /etc/x ../x\nuse gone\nfile ~//etc/passwd\nfile /a/../b\n",
            f.host.home.display()
        ),
    );
    let error = Config::load(&f.host).err().unwrap().to_string();
    for i in 1..=8 {
        assert!(error.contains(&format!("base.conf:{i}:")), "{error}");
    }
}

#[test]
fn expand_directories_and_follow_each_link_once() {
    let f = Fixture::new();
    f.write("base.conf", "file ~/.config/app\nfile /etc/a shared\nfile /etc/b shared\n");
    let dir = f.write("files/base/app/a", "a").parent().unwrap().to_owned();
    let other = f.write("shared/b", "b");
    f.write("files/base/shared", "c");
    symlink(other.parent().unwrap(), dir.join("nested")).unwrap();
    symlink(&dir, dir.join("up")).unwrap();
    let c = Config::load(&f.host).unwrap();
    assert_eq!(
        c.modules["base"].files.iter().map(|p| f.host.show(&p.target)).collect::<Vec<_>>(),
        ["~/.config/app/a", "~/.config/app/nested/b", "/etc/a", "/etc/b"]
    );
}

#[test]
fn edit_packages_preserves_links_comments_and_order() {
    let f = Fixture::new();
    let path = f.write("base.conf", "git # note\n\nvim\nlinger\n");
    let linked = f.host.home.join("outside");
    fs::rename(&path, &linked).unwrap();
    symlink(&linked, &path).unwrap();
    f.host.add("base", &["jq".into(), "jj".into()]).unwrap();
    assert!(path.is_symlink());
    assert_eq!(fs::read_to_string(&linked).unwrap(), "git # note\n\nvim\njq\njj\nlinger\n");
    assert!(f.host.add("base", &["jq".into()]).is_err());
    let other = f.write("extra.conf", "vim\n");
    f.host.remove(&["vim".into()]).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "git # note\n\njq\njj\nlinger\n");
    assert_eq!(fs::read_to_string(other).unwrap(), "");
}

#[test]
fn edit_machine_and_protect_transitive_modules() {
    let f = Fixture::new();
    f.write("nested.conf", "");
    f.host.switch("extra", false).unwrap();
    f.host.switch("nested", true).unwrap();
    let path = f.host.config.join("Desk.conf");
    assert_eq!(fs::read_to_string(&path).unwrap(), "use base nested  # a comment\n");
    f.host.switch("base", false).unwrap();
    f.host.switch("nested", false).unwrap();
    f.host.switch("base", true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "use base\n");
    f.write("base.conf", "use extra");
    assert!(f.host.switch("extra", false).is_err());
    f.write("nested.conf", "use Desk");
    assert!(f.host.switch("nested", true).is_err());
}

#[test]
fn adopt_and_restore() {
    let f = Fixture::new();
    f.write("base.conf", "file ~/.bashrc");
    let src = f.write("files/base/bashrc", "theirs");
    let dest = f.host.home.join(".bashrc");
    f.write("../.bashrc", "mine");
    f.host.home_file("~/.bashrc", true).unwrap();
    assert_eq!(fs::read_link(&dest).unwrap(), src);
    assert_eq!(fs::read_to_string(&src).unwrap(), "mine");
    assert!(f.host.home_file("~/.bashrc", true).is_err());
    fs::remove_file(&dest).unwrap();
    f.write("../.bashrc", "different");
    f.host.home_file("~/.bashrc", false).unwrap();
    let backup = f.host.data.join("replaced").read_dir().unwrap().next().unwrap().unwrap().path().join(".bashrc");
    assert_eq!(fs::read_to_string(backup).unwrap(), "different");
    assert_eq!(fs::read_to_string(dest).unwrap(), "mine");
}

#[test]
fn package_replacement_is_installed_first_and_unmanaged_packages_stay() {
    let f = Fixture::new();
    f.install("speshell-git", 0, "%PROVIDES%\nspeshell\n\n");
    f.install("loose", 0, "");
    f.install("dep", 1, "");
    f.write("base.conf", "speshell\ndep\n");
    let p = f.plan(State::default(), &[]).unwrap();
    assert_eq!(p.changes(), [Change::Explicit("dep".into())]);
    assert_eq!(p.undeclared(), ["loose"]);
    assert!(f.plan(State::default(), &["speshell-git"]).is_err());
    assert!(f.plan(State::default(), &["dep"]).is_err());
    assert!(f.plan(State::default(), &["absent"]).is_err());
    f.write("base.conf", "speshell-bin");
    let p = f.plan(State { packages: vec!["speshell-git".into()], ..Default::default() }, &[]).unwrap();
    assert_eq!(p.changes(), [Change::Install("speshell-bin".into()), Change::Remove("speshell-git".into())]);
    assert!(p.destructive());
}

#[test]
fn explicit_dependency_is_demoted() {
    let f = Fixture::new();
    f.install("lib", 0, "");
    f.install("app", 0, "%DEPENDS%\nlib\n\n");
    let plan = f.plan(State::default(), &["lib"]).unwrap();
    assert_eq!(plan.changes(), [Change::Demote("lib".into(), vec!["app".into()])]);
}

#[test]
fn links_drift_hooks_and_once_only_runs() {
    let f = Fixture::new();
    f.write("base.conf", "file ~/new\nfile ~/same\nfile ~/diff\nfile ~/mine\nfile ~/broken\non ~/*: reload\nrun build");
    f.write("extra.conf", "file ~/another\nrun build");
    f.write("files/extra/another", "other");
    for name in ["new", "same", "diff", "mine", "broken"] {
        f.write(&format!("files/base/{name}"), "a");
    }
    f.write("../same", "a");
    f.write("../diff", "b");
    symlink(f.host.home.join("same"), f.host.home.join("mine")).unwrap();
    symlink(f.host.home.join("missing"), f.host.home.join("broken")).unwrap();
    let p = f.plan(State::default(), &[]).unwrap();
    let linked = p
        .changes()
        .iter()
        .filter_map(|c| if let Change::File { target, changed, .. } = c { Some((f.host.show(target), *changed)) } else { None })
        .collect::<Vec<_>>();
    assert_eq!(linked, [("~/new".into(), true), ("~/same".into(), false), ("~/broken".into(), true), ("~/another".into(), true)]);
    assert_eq!(p.drift().len(), 2);
    assert_eq!(p.changes().iter().filter(|c| matches!(c, Change::Trigger { user: true, .. })).count(), 1);
    assert_eq!(p.changes().iter().filter(|c| matches!(c, Change::Run { .. })).count(), 1);
    let next = f.plan(State { ran: vec!["build".into()], ..Default::default() }, &[]).unwrap();
    assert!(!next.changes().iter().any(|c| matches!(c, Change::Run { .. })));
}

#[test]
fn old_copy_records_preserve_unknown_originals() {
    let f = Fixture::new();
    let root = f.root.path();
    let mut files = BTreeMap::new();
    for (name, original) in [("legacy", None), ("ours", Some(false)), ("kept", Some(true))] {
        let file = root.join(name);
        fs::write(&file, "user contents").unwrap();
        files.insert(file, Record::Copy { module: "old".into(), sha: "abc".into(), size: None, mtime: None, mode: None, original });
    }
    let state = State { files, ..Default::default() };
    state.save(&f.host).unwrap();
    let p = f.plan(State::read(&f.host).unwrap(), &[]).unwrap();
    assert!(matches!(
        p.changes(),
        [
            Change::File { action: FileAction::Restore, .. },
            Change::File { action: FileAction::Forget(None), .. },
            Change::File { action: FileAction::Delete, .. }
        ]
    ));
}

#[test]
fn corrupt_state_and_overlapping_applies_stop() {
    let f = Fixture::new();
    let lock = f.host.lock().unwrap();
    assert!(f.host.lock().is_err());
    drop(lock);
    for input in ["[]", "{broken", r#"{"files":{"/../bad":{"kind":"link","module":"base"}}}"#] {
        fs::write(f.host.data.join("state.json"), input).unwrap();
        assert!(State::read(&f.host).is_err());
    }
    fs::write(f.host.data.join("state.json"), r#"{"packages":["git"],"services":["user app.service"],"files":{},"ran":["make"]}"#).unwrap();
    assert_eq!(State::read(&f.host).unwrap().ran, ["make"]);
    assert!(Path::new(&f.host.data).is_dir());
}

#[test]
fn rejects_bare_keywords_conf_dirs_case_collisions_and_cycle_enable() {
    let f = Fixture::new();
    for kw in ["use", "service", "user-service", "group", "run", "on"] {
        f.write("base.conf", &format!("{kw}\n"));
        assert!(Config::load(&f.host).is_err(), "bare keyword {kw} should fail");
    }
    f.write("base.conf", "");
    // Conf directory is rejected.
    fs::create_dir_all(f.host.config.join("bogus.conf")).unwrap();
    assert!(Config::read(&f.host).is_err());
    fs::remove_dir(f.host.config.join("bogus.conf")).unwrap();
    // Case-colliding host modules are rejected.
    f.write("desk.conf", "");
    assert!(Config::read(&f.host).is_err());
    fs::remove_file(f.host.config.join("desk.conf")).unwrap();
    // Enabling an inactive module that contains an internal cycle is rejected.
    f.write("cyc_a.conf", "use cyc_b\n");
    f.write("cyc_b.conf", "use cyc_a\n");
    assert!(f.host.switch("cyc_a", true).is_err());
}

#[test]
fn removing_requirer_and_dependency_together_removes_both() {
    let f = Fixture::new();
    f.install("lib", 0, "");
    f.install("app", 0, "%DEPENDS%\nlib\n\n");
    let plan = f.plan(State::default(), &["lib", "app"]).unwrap();
    assert_eq!(plan.changes(), [Change::Remove("app".into()), Change::Remove("lib".into())]);
}

#[test]
fn retiring_dependencies_of_a_kept_package_propagates_through_the_chain() {
    let f = Fixture::new();
    f.install("keep", 0, "%DEPENDS%\nz\n\n");
    f.install("z", 0, "%DEPENDS%\nb\n\n");
    f.install("b", 0, "%DEPENDS%\na\n\n");
    f.install("a", 0, "");
    f.install("discard", 0, "%DEPENDS%\na\n\n");
    let plan = f.plan(State::default(), &["a", "b", "z", "discard"]).unwrap();
    assert_eq!(
        plan.changes(),
        [
            Change::Demote("a".into(), vec!["b".into()]),
            Change::Demote("b".into(), vec!["z".into()]),
            Change::Demote("z".into(), vec!["keep".into()]),
            Change::Remove("discard".into()),
        ]
    );
}

#[test]
fn retiring_a_dependency_cycle_keeps_it_only_when_still_needed() {
    let f = Fixture::new();
    f.install("a", 0, "%DEPENDS%\nb\n\n");
    f.install("b", 0, "%DEPENDS%\na\n\n");
    let plan = f.plan(State::default(), &["a", "b"]).unwrap();
    assert_eq!(plan.changes(), [Change::Remove("a".into()), Change::Remove("b".into())]);
    f.install("keep", 0, "%DEPENDS%\nb\n\n");
    let plan = f.plan(State::default(), &["a", "b"]).unwrap();
    assert!(plan.changes().iter().all(|c| matches!(c, Change::Demote(..))));
}

#[test]
fn adopt_normalizes_dots_and_triggers_distinguish_root_vs_user() {
    let f = Fixture::new();
    f.write("base.conf", "file ~/.bashrc\non /etc/a: reload\non ~/.bashrc: reload\n");
    let src = f.write("files/base/bashrc", "theirs");
    let dest = f.host.home.join(".bashrc");
    f.write("../.bashrc", "mine");
    f.host.home_file("~/sub/../.bashrc/", true).unwrap();
    assert_eq!(fs::read_link(&dest).unwrap(), src);
    let desired = crate::plan::Desired {
        hooks: vec![(glob::Pattern::new("/etc/a").unwrap(), "reload".into()), (glob::Pattern::new("~/.bashrc").unwrap(), "reload".into())],
        ..Default::default()
    };
    let triggers = desired.triggers(&f.host, &[PathBuf::from("/etc/a"), dest]);
    assert_eq!(triggers.len(), 2);
}

#[test]
fn sync_carries_edits_both_ways_and_a_clash_touches_no_file() {
    let root = tempfile::tempdir().unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    git(root.path(), &["init", "-q", "--bare", "-b", "main", "remote"]);
    let computer = |name: &str| {
        git(root.path(), &["clone", "-q", "remote", name]);
        let dir = root.path().join(name);
        for (key, value) in [("user.name", name), ("user.email", "nobody@example.org"), ("commit.gpgsign", "false")] {
            git(&dir, &["config", key, value]);
        }
        Host { config: dir.join("system"), data: dir.join("state"), home: root.path().into(), name: name.into(), user: "alice".into() }
    };
    let write = |host: &Host, path: &str, text: &str| {
        let path = host.config.parent().unwrap().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    let read = |host: &Host, path: &str| fs::read_to_string(host.config.parent().unwrap().join(path)).unwrap();

    let nave = computer("nave");
    write(&nave, "config.ini", "one\n\n\n\ntwo\n");
    write(&nave, "system/base.conf", "git\n");
    git(&root.path().join("nave"), &["checkout", "-q", "-B", "main"]);
    git(&root.path().join("nave"), &["add", "--all"]);
    git(&root.path().join("nave"), &["commit", "-q", "-m", "first"]);
    git(&root.path().join("nave"), &["push", "-q", "-u", "origin", "main"]);
    let note = computer("note");
    assert!(note.sync().unwrap().is_empty());

    // Different lines of one file merge, and a module that arrives asks for an apply.
    write(&nave, "config.ini", "ONE\n\n\n\ntwo\n");
    write(&nave, "system/base.conf", "git\njq\n");
    write(&nave, "system/files/base/é", "");
    let sync = nave.sync().unwrap();
    assert_eq!(sync.sending, ["config.ini", "system/base.conf", "system/files/base/é (new)"]);
    assert!(sync.receiving.is_empty() && !sync.needs_apply());
    sync.run().unwrap();
    assert_eq!(git(&root.path().join("nave"), &["log", "-1", "--format=%s"]), "nave: config.ini, base.conf, é\n");
    write(&note, "config.ini", "one\n\n\n\nTWO\n");
    let sync = note.sync().unwrap();
    assert_eq!((sync.sending.len(), sync.receiving.len(), sync.needs_apply()), (1, 3, true));
    sync.run().unwrap();
    nave.sync().unwrap().run().unwrap();
    assert_eq!(read(&nave, "config.ini"), "ONE\n\n\n\nTWO\n");
    assert!(nave.sync().unwrap().is_empty() && note.sync().unwrap().is_empty());

    // The desktop reads these files live, so it never sees a clash in them.
    write(&nave, "config.ini", "nave\n");
    nave.sync().unwrap().run().unwrap();
    write(&note, "config.ini", "note\n");
    let error = note.sync().unwrap().run().unwrap_err().to_string();
    assert!(error.contains("the same part of config.ini"), "{error}");
    assert_eq!(read(&note, "config.ini"), "note\n");
    assert_eq!(git(&root.path().join("note"), &["status", "--porcelain"]), "");

    // Without the remote, edits stay as they are, uncommitted.
    fs::rename(root.path().join("remote"), root.path().join("away")).unwrap();
    write(&nave, "config.ini", "later\n");
    assert!(nave.sync().is_err());
    assert_eq!(git(&root.path().join("nave"), &["status", "--porcelain"]), " M config.ini\n");
}
