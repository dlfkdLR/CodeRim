//! Snapshot reader. Claude hook invocations are dispatched to a sibling
//! executable so usage, watch and doctor cannot access logins or make requests.
#![forbid(unsafe_code)]

mod doctor;
mod options;
mod render;

use coderim_contracts::{Profile, SCHEMA_VERSION, Snapshot, Timestamp, catalog, read_snapshot};
use jiff::tz::TimeZone;
use options::{Command, Options};
use std::{
    env,
    io::{self, IsTerminal, Write},
    process::{Command as Process, ExitCode},
};

enum Failure {
    Arguments(&'static str),
    Unavailable(String),
}

impl From<coderim_contracts::Error> for Failure {
    fn from(error: coderim_contracts::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

fn write_line(bytes: &[u8], clear: bool) -> Result<bool, Failure> {
    let write = || -> io::Result<()> {
        let mut out = io::stdout().lock();
        if clear {
            out.write_all(b"\x1b[H\x1b[J")?;
        }
        out.write_all(bytes)?;
        out.write_all(b"\n")?;
        out.flush()
    };
    match write() {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(false),
        Err(_) => Err(Failure::Unavailable(
            "Could not write command output.".to_owned(),
        )),
    }
}

fn json_line(value: &impl serde::Serialize, pretty: bool) -> Result<(), Failure> {
    let bytes = if pretty {
        serde_json::to_vec_pretty(value)
    } else {
        serde_json::to_vec(value)
    }
    .map_err(|_| Failure::Unavailable("Could not encode command output.".to_owned()))?;
    write_line(&bytes, false)?;
    Ok(())
}

fn fresh(
    options: &Options,
    now: Timestamp,
    zone: &TimeZone,
) -> Result<Snapshot, coderim_contracts::Error> {
    Ok(read_snapshot(&options.path()?, options.profile)?.evaluated(options.profile, now, zone))
}

fn claude(command: &str, replace: bool) -> Result<(), Failure> {
    let unavailable = || {
        Failure::Unavailable(
            "Claude helper unavailable. Check the CodeRim Preview installation.".to_owned(),
        )
    };
    let executable = env::current_exe().map_err(|_| unavailable())?;
    let helper = executable
        .parent()
        .ok_or_else(unavailable)?
        .join(format!("coderim-claude-bridge{}", env::consts::EXE_SUFFIX));
    let mut process = Process::new(helper);
    process.arg(command);
    if replace {
        process.arg("--replace-statusline");
    }
    let status = process.status().map_err(|_| unavailable())?;
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Unavailable(
            "Claude helper could not complete the command.".to_owned(),
        ))
    }
}

fn run(options: &Options) -> Result<(), Failure> {
    let mac = options.profile == Profile::Mac;
    match options.command {
        Command::Help => {
            let text = if mac {
                options::MAC_HELP
            } else {
                options::WINDOWS_HELP
            };
            write_line(text.as_bytes(), false)?;
        }
        Command::Version => {
            let version = env!("CARGO_PKG_VERSION");
            let label = if mac {
                format!("schema {SCHEMA_VERSION}")
            } else {
                "Windows companion".to_owned()
            };
            write_line(format!("CodeRim CLI {version} ({label})").as_bytes(), false)?;
        }
        Command::Path => {
            write_line(options.path()?.to_string_lossy().as_bytes(), false)?;
        }
        Command::Providers => {
            if options.json {
                json_line(&catalog(), options.pretty)?;
            } else {
                let text = catalog()
                    .iter()
                    .map(|p| format!("{}  {}", p.id, p.name))
                    .collect::<Vec<_>>()
                    .join("\n");
                write_line(text.as_bytes(), false)?;
            }
        }
        Command::Doctor => {
            let report = doctor::diagnose(
                fresh(options, Timestamp::now(), &TimeZone::system()),
                options.profile,
            );
            if options.json {
                json_line(&report, options.pretty)?;
            } else {
                write_line(report.text().as_bytes(), false)?;
            }
        }
        Command::Claude(command) => claude(command, options.replace_statusline)?,
        Command::Query(view) => loop {
            let now = Timestamp::now();
            let zone = TimeZone::system();
            let mut snapshot = fresh(options, now, &zone)?;
            snapshot.providers.retain(|row| options.matches(row));
            if snapshot.providers.is_empty() && !options.allow_empty() {
                return Err(Failure::Unavailable(
                    "No snapshot for this provider. Open CodeRim Preview to update usage."
                        .to_owned(),
                ));
            }
            let payload = if options.json {
                snapshot.cli_json(
                    options.profile,
                    view,
                    options.period,
                    options.pretty && options.watch.is_none(),
                )?
            } else {
                render::text(&snapshot, options, view, now, &zone).into_bytes()
            };
            let clear =
                mac && !options.json && options.watch.is_some() && io::stdout().is_terminal();
            if !write_line(&payload, clear)? {
                break;
            }
            let Some(interval) = options.watch else {
                break;
            };
            std::thread::sleep(interval);
        },
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1).peekable();
    let mut profile = Profile::native();
    let result = (|| {
        if args.peek().is_some_and(|name| name == "--profile") {
            args.next();
            profile = match args.next().and_then(|s| s.into_string().ok()).as_deref() {
                Some("macos" | "mac") => Profile::Mac,
                Some("windows") => Profile::Windows,
                _ => {
                    return Err(Failure::Arguments(
                        "Choose --profile macos or --profile windows.",
                    ));
                }
            };
        }
        let options = Options::parse(profile, args).map_err(Failure::Arguments)?;
        run(&options)
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let (code, message) = match error {
                Failure::Arguments(reason) => (64, reason.to_owned()),
                Failure::Unavailable(reason) => (69, reason),
            };
            if profile == Profile::Windows {
                let _ = writeln!(io::stderr(), "{message}");
                ExitCode::FAILURE
            } else {
                let _ = writeln!(io::stderr(), "coderim: {message}");
                ExitCode::from(code)
            }
        }
    }
}
