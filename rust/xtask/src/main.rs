use std::{
    env,
    ffi::OsString,
    path::Path,
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, String>;

macro_rules! ensure {
    ($condition:expr, $($message:tt)*) => {
        if !$condition {
            return Err(format!($($message)*));
        }
    };
}

mod bundle;
mod ledger;

const CATALOG: &str = "rust/crates/contracts/resources/providers.json";
const USAGE: &str =
    "Usage: cargo run --locked -p xtask -- ledger | implementation | check | bundle DIR";

// Keep commands explicit. None of these steps assembles, mounts, installs, publishes or
// deploys a candidate. Source and candidate verification are separate operations.
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };
const CHECKS: &[(&str, &[&str])] = &[
    (PYTHON, &["-B", "Tests/Scripts/rust_validation_tests.py"]),
    (PYTHON, &["-B", "Scripts/validate_docs.py"]),
    (
        PYTHON,
        &["-B", "website/scripts/sync-providers.py", "--check"],
    ),
    (
        PYTHON,
        &["-B", "-m", "unittest", "rust.compat.test_packages"],
    ),
    (
        "cargo",
        &["run", "--locked", "-p", "coderim-site", "--", "--check"],
    ),
    (PYTHON, &["-B", "Scripts/verify_rust.py"]),
];

fn check(root: &Path) -> Result<()> {
    bundle::check_inputs(root)?;
    for &(program, args) in CHECKS {
        let cwd = if program == "cargo" {
            root.join("rust")
        } else {
            root.to_owned()
        };
        let step = format!("{program} {}", args.join(" "));
        println!("+ {step}");
        let status = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .status()
            .map_err(|_| format!("could not start {step}"))?;
        ensure!(status.success(), "{step} failed ({status})");
    }
    Ok(())
}

fn run(root: &Path, args: &[OsString]) -> Result<()> {
    match args {
        [action, dir] if action == "bundle" => bundle::verify(root, Path::new(dir)),
        [action] if action == "ledger" || action == "implementation" || action == "check" => {
            let report = ledger::verify(root)?;
            report.print();
            if action == "implementation" {
                report.require_implementation()?;
            } else if action == "check" {
                check(root)?;
            }
            Ok(())
        }
        [action] if action == "--help" || action == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root");
    match run(root, &env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_plan_is_verification_only_and_rejects_extra_arguments() {
        assert_eq!(CHECKS.len(), 6);
        assert_eq!(
            CHECKS
                .iter()
                .filter(|(_, args)| args.contains(&"--check"))
                .count(),
            2
        );
        assert!(
            CHECKS
                .iter()
                .all(|(tool, _)| matches!(*tool, PYTHON | "cargo"))
        );
        for args in [
            vec![],
            vec!["bundle"],
            vec!["check", "publish"],
            vec!["deploy"],
        ] {
            let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(run(Path::new("."), &args).unwrap_err(), USAGE);
        }
    }
}
