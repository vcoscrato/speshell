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
  speshell-system init
  speshell-system add MODULE PACKAGE...
  speshell-system remove PACKAGE...
  speshell-system enable MODULE | disable MODULE
  speshell-system adopt FILE | restore FILE";

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let hold = args.iter().any(|s| s == "--hold");
    let result = dispatch(&args);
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

fn dispatch(argv: &[String]) -> Result<()> {
    let (cmd, args) = argv.split_first().map_or(("status", &[][..]), |(cmd, args)| (cmd.as_str(), args));
    if matches!(cmd, "help" | "-h" | "--help") {
        println!("{HELP}");
        return Ok(());
    }
    let host = Host::current()?;
    let _lock = if cmd == "status" { None } else { Some(host.lock()?) };
    match (cmd, args) {
        ("init", []) => {
            let len = host.init()?;
            println!("Wrote {}.conf with {len} packages.", host.name);
        }
        ("add", [id, names @ ..]) => host.add(id, names)?,
        ("remove", names) => host.remove(names)?,
        ("enable" | "disable", [id]) => host.switch(id, cmd == "enable")?,
        ("adopt" | "restore", [path]) => host.home_file(path, cmd == "adopt")?,
        ("status" | "apply" | "update", _) => {
            let mut yes = false;
            let mut after = false;
            let mut remove = vec![];
            let mut args_iter = args.iter();
            while let Some(arg) = args_iter.next() {
                match arg.as_str() {
                    "--yes" if cmd != "status" => yes = true,
                    "--hold" if cmd != "status" => {}
                    "--after-update" if cmd == "apply" => after = true,
                    "--remove" if cmd != "update" => {
                        let Some(pkg) = args_iter.next() else { bail!("--remove takes a package") };
                        remove.push(pkg.clone());
                    }
                    _ => bail!("{HELP}"),
                }
            }
            if cmd == "update" {
                println!(":: Updating the system");
                let executable = env::current_exe()?;
                host.upgrade()?;
                // A pacman upgrade may have replaced both this executable and libalpm.
                return Err(Command::new(executable).args(["apply", "--after-update"]).args(args).exec().into());
            }
            let plan = host.plan(&remove)?;
            print_plan(&host, &plan);
            if cmd == "apply" && !plan.changes().is_empty() && (yes || (after && !plan.destructive()) || prompt("\nApply? [Y/n] ")?) {
                plan.apply()?;
                println!("\nApplied the plan for {}.", host.name);
            }
        }
        _ => bail!("{HELP}"),
    }
    Ok(())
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
