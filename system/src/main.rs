use anyhow::{Result, bail};
use speshell_system::{Host, Plan};
use std::{
    env,
    io::{self, Write},
    os::unix::process::CommandExt,
    process::{Command, ExitCode},
};

const HELP: &str = "Manage this Arch machine from ~/.config/speshell/system/

  speshell-system [status [--remove PACKAGE]...]
  speshell-system apply [--yes] [--hold] [--remove PACKAGE]...
  speshell-system update [--yes] [--hold]
  speshell-system sync [--yes] [--hold]
  speshell-system init
  speshell-system add MODULE PACKAGE...
  speshell-system remove PACKAGE...
  speshell-system enable MODULE | disable MODULE
  speshell-system adopt FILE | restore FILE";

enum Action<'a> {
    Help,
    Init,
    Add(&'a str, &'a [String]),
    Remove(&'a [String]),
    Switch(&'a str, bool),
    HomeFile(&'a str, bool),
    Status { remove: Vec<String> },
    Apply { yes: bool, after: bool, remove: Vec<String> },
    Update { raw_args: &'a [String] },
    Sync { yes: bool },
}

fn parse(argv: &[String]) -> Result<(Action<'_>, bool)> {
    let (cmd, args) = argv.split_first().map_or(("status", &[][..]), |(c, a)| (c.as_str(), a));
    if matches!(cmd, "help" | "-h" | "--help") {
        return Ok((Action::Help, false));
    }
    let action = match (cmd, args) {
        ("init", []) => (Action::Init, false),
        ("add", [id, names @ ..]) if !names.is_empty() => (Action::Add(id, names), false),
        ("remove", names) if !names.is_empty() => (Action::Remove(names), false),
        ("enable" | "disable", [id]) => (Action::Switch(id, cmd == "enable"), false),
        ("adopt" | "restore", [path]) => (Action::HomeFile(path, cmd == "adopt"), false),
        ("status" | "apply" | "update" | "sync", _) => {
            let (mut yes, mut hold, mut after, mut remove) = (false, false, false, Vec::new());
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                match arg.as_str() {
                    "--yes" if cmd != "status" => yes = true,
                    "--hold" if cmd != "status" => hold = true,
                    "--after-update" if cmd == "apply" => after = true,
                    "--remove" if matches!(cmd, "status" | "apply") => {
                        let Some(pkg) = iter.next() else { bail!("--remove takes a package") };
                        remove.push(pkg.clone());
                    }
                    _ => bail!("{HELP}"),
                }
            }
            let act = match cmd {
                "status" => Action::Status { remove },
                "apply" => Action::Apply { yes, after, remove },
                "sync" => Action::Sync { yes },
                _ => Action::Update { raw_args: args },
            };
            (act, hold)
        }
        _ => bail!("{HELP}"),
    };
    Ok(action)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let (parsed, hold) = match parse(&args) {
        Ok((act, hold)) => (Ok(act), hold),
        Err(e) => (Err(e), false),
    };
    let result = parsed.and_then(run_action);
    if let Err(e) = &result {
        eprintln!("speshell-system: {e:#}");
        if hold {
            eprintln!("Stopped at this step. Later steps did not run.");
        }
    }
    if hold {
        let _ = prompt("\nPress Enter to close. ");
    }
    if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn prompt(question: &str) -> Result<bool> {
    print!("{question}");
    io::stdout().flush()?;
    let mut answer = String::new();
    Ok(io::stdin().read_line(&mut answer)? > 0 && matches!(answer.trim().to_ascii_lowercase().as_str(), "" | "y" | "yes"))
}

fn run_action(action: Action<'_>) -> Result<()> {
    if matches!(action, Action::Help) {
        println!("{HELP}");
        return Ok(());
    }
    let host = Host::current()?;
    let _lock = if matches!(action, Action::Status { .. }) { None } else { Some(host.lock()?) };
    match action {
        Action::Help => unreachable!(),
        Action::Init => println!("Wrote {}.conf with {} packages.", host.name, host.init()?),
        Action::Add(id, names) => host.add(id, names)?,
        Action::Remove(names) => host.remove(names)?,
        Action::Switch(id, on) => host.switch(id, on)?,
        Action::HomeFile(path, adopt) => host.home_file(path, adopt)?,
        Action::Update { raw_args } => {
            println!(":: Updating the system");
            let executable = env::current_exe()?;
            host.upgrade()?;
            // A pacman upgrade may have replaced both this executable and libalpm.
            return Err(Command::new(executable).args(["apply", "--after-update"]).args(raw_args).exec().into());
        }
        Action::Status { remove } => print_plan(&host, &host.plan(&remove)?),
        Action::Apply { yes, after, remove } => apply(&host, &remove, |plan| yes || (after && !plan.destructive()))?,
        Action::Sync { yes } => {
            let sync = host.sync()?;
            print_paths("Sending", &sync.sending);
            print_paths("Receiving", &sync.receiving);
            if sync.is_empty() || !(yes || prompt("\nSync? [Y/n] ")?) {
                return Ok(());
            }
            sync.run()?;
            println!("\nSynced.");
            if sync.needs_apply() {
                println!();
                apply(&host, &[], |_| false)?;
            }
        }
    }
    Ok(())
}

/// Shows the plan and applies it once `agreed`, or once the user says so.
fn apply(host: &Host, remove: &[String], agreed: impl FnOnce(&Plan) -> bool) -> Result<()> {
    let plan = host.plan(remove)?;
    print_plan(host, &plan);
    if !plan.changes().is_empty() && (agreed(&plan) || prompt("\nApply? [Y/n] ")?) {
        plan.apply()?;
        println!("\nApplied the plan for {}.", host.name);
    }
    Ok(())
}

fn print_paths(title: &str, paths: &[String]) {
    println!("{title}");
    if paths.is_empty() {
        println!("  nothing");
    }
    for path in paths {
        println!("  {path}");
    }
}

fn print_plan(host: &Host, plan: &Plan) {
    if !plan.undeclared().is_empty() || !plan.drift().is_empty() {
        println!("Needs your decision");
        if !plan.undeclared().is_empty() {
            println!("  Installed but undeclared\n  {}", plan.undeclared().join(" "));
        }
        for issue in plan.drift() {
            println!("  {issue}");
        }
        println!();
    }
    if plan.changes().is_empty() {
        if plan.drift().is_empty() {
            println!("{} is in sync.", host.name);
        }
        return;
    }
    println!("On apply");
    for item in plan.changes() {
        println!("  {}", item.describe(host));
    }
}
