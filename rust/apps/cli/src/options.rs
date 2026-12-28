use coderim_contracts::{Period, Profile, Provider, View, default_snapshot_path, provider};
use std::{env, ffi::OsString, path::PathBuf, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Query(View),
    Providers,
    Doctor,
    Path,
    Version,
    Help,
    Claude(&'static str),
}

#[derive(Debug)]
enum Selection {
    Enabled,
    All,
    Both,
    One(String),
}

#[derive(Debug)]
pub struct Options {
    pub profile: Profile,
    pub command: Command,
    pub period: Period,
    pub json: bool,
    pub pretty: bool,
    pub color: Option<bool>,
    pub width: Option<usize>,
    pub watch: Option<Duration>,
    pub replace_statusline: bool,
    selection: Selection,
    snapshot: Option<PathBuf>,
}

type Arguments<T> = Result<T, &'static str>;

impl Options {
    pub fn parse(profile: Profile, mut args: impl Iterator<Item = OsString>) -> Arguments<Self> {
        let mac = profile == Profile::Mac;
        let mut options = Self {
            profile,
            command: Command::Query(View::Usage),
            selection: Selection::Enabled,
            period: Period::Today,
            json: false,
            pretty: !mac,
            color: None,
            width: None,
            watch: None,
            snapshot: None,
            replace_statusline: false,
        };
        let mut first = true;
        while let Some(os) = args.next() {
            let flag = os.to_str().ok_or("Expected a command or option.")?;
            if first && !flag.starts_with('-') {
                options.command = match flag {
                    "usage" => Command::Query(View::Usage),
                    "tokens" => Command::Query(View::Tokens),
                    "limits" => Command::Query(View::Limits),
                    "providers" if mac => Command::Providers,
                    "path" => Command::Path,
                    "version" if !mac => Command::Version,
                    "help" => Command::Help,
                    "doctor" => Command::Doctor,
                    "claude-connect" if !mac => Command::Claude("claude-connect"),
                    "claude-disconnect" if !mac => Command::Claude("claude-disconnect"),
                    "claude-status" if !mac => Command::Claude("claude-status"),
                    "claude-session-start" if !mac => Command::Claude("claude-session-start"),
                    _ => return Err("Unknown command. Use --help for available commands."),
                };
                first = false;
                continue;
            }
            first = false;
            let mut value = || {
                args.next()
                    .and_then(|s| s.into_string().ok())
                    .ok_or("An option value is missing.")
            };
            match flag {
                "--version" => options.command = Command::Version,
                "-V" if mac => options.command = Command::Version,
                "--help" => options.command = Command::Help,
                "-h" if mac => options.command = Command::Help,
                "--provider" => {
                    let name = value()?;
                    options.selection = match name.as_str() {
                        "all" if mac => Selection::All,
                        "both" if mac => Selection::Both,
                        "antigravity" if mac => Selection::One("gemini".to_owned()),
                        id if provider(id).is_some() => Selection::One(name),
                        _ => return Err("Unknown provider."),
                    };
                }
                "--period" => {
                    let name = value()?;
                    options.period = Period::ALL
                        .into_iter()
                        .find(|p| p.as_str() == name)
                        .ok_or("Period must be today, week, month or all-time.")?;
                }
                "--format" => {
                    options.json = match value()?.as_str() {
                        "json" => true,
                        "text" => false,
                        _ => return Err("Format must be text or json."),
                    }
                }
                "--json" if mac || options.command == Command::Doctor => options.json = true,
                "--pretty" => options.pretty = true,
                "--snapshot" => {
                    let path = PathBuf::from(args.next().ok_or("Missing snapshot path.")?);
                    options.snapshot = Some(if mac {
                        let expanded = if let Ok(relative) = path.strip_prefix("~") {
                            PathBuf::from(env::var_os("HOME").ok_or("Missing home directory.")?)
                                .join(relative)
                        } else {
                            path
                        };
                        std::path::absolute(expanded).map_err(|_| "Invalid snapshot path.")?
                    } else {
                        path
                    });
                }
                "--watch" => {
                    let text = value()?;
                    let seconds = if mac {
                        text.parse::<f64>().ok()
                    } else {
                        text.parse::<u32>().ok().map(f64::from)
                    }
                    .filter(|s| (1.0..=3600.0).contains(s))
                    .ok_or("Watch interval must be 1 to 3600 seconds.")?;
                    options.watch = Some(Duration::from_secs_f64(seconds));
                }
                "--width" if mac => {
                    options.width = Some(
                        value()?
                            .parse::<usize>()
                            .ok()
                            .filter(|n| (40..=200).contains(n))
                            .ok_or("Width must be 40 to 200 columns.")?,
                    )
                }
                "--color" if mac => {
                    options.color = match value()?.as_str() {
                        "always" => Some(true),
                        "never" => Some(false),
                        "auto" => None,
                        _ => return Err("Color must be auto, always or never."),
                    }
                }
                "--no-color" => options.color = Some(false),
                "--replace-statusline" if !mac => options.replace_statusline = true,
                _ => return Err("Unknown option. Use --help for available options."),
            }
        }
        if mac && options.pretty && !options.json {
            return Err("--pretty requires --format json or --json.");
        }
        if options.watch.is_some() && !matches!(options.command, Command::Query(_)) {
            return Err("--watch requires usage, tokens or limits.");
        }
        if options.replace_statusline && options.command != Command::Claude("claude-connect") {
            return Err("--replace-statusline requires claude-connect.");
        }
        Ok(options)
    }

    pub fn path(&self) -> Result<PathBuf, coderim_contracts::Error> {
        self.snapshot
            .clone()
            .map_or_else(|| default_snapshot_path(self.profile), Ok)
    }

    pub fn matches(&self, row: &Provider) -> bool {
        if self.profile == Profile::Windows && !row.enabled {
            return false;
        }
        match &self.selection {
            Selection::Enabled => row.enabled,
            Selection::All => true,
            Selection::Both => matches!(row.id.as_str(), "codex" | "claude"),
            Selection::One(id) => *id == row.id,
        }
    }

    pub fn allow_empty(&self) -> bool {
        self.profile == Profile::Windows && matches!(self.selection, Selection::Enabled)
    }
}

pub const MAC_HELP: &str = "CodeRim Preview CLI

Usage: coderim-preview [usage|tokens|limits|providers|path|doctor] [options]

  --provider ID|both|all             Default is enabled providers
  --period today|week|month|all-time Select local token period for text
  --format text|json                 Default is text
  --json                             Alias for --format json
  --pretty                           Pretty-print JSON
  --snapshot PATH                    Override the preview snapshot
  --watch SECONDS                    Reread every 1 to 3600 seconds
  --color auto|always|never          Configure terminal colors
  --no-color                         Disable terminal colors
  --width 40…200                     Set text width
  -h, --help                         Show help
  -V, --version                      Show version

Inspect local readings with coderim-preview tokens --provider codex --period week.
JSON keeps all periods and sections. Watch emits one compact document per line.
doctor reports local snapshot health without names, logins, paths or requests.
Exit codes are 0 for success, 64 for invalid arguments and 69 for unavailable data.";

pub const WINDOWS_HELP: &str = "CodeRim Preview CLI

  coderim-preview [usage|tokens|limits] [--provider ID] [--period today|week|month|all-time]
                  [--format text|json] [--pretty] [--watch SECONDS] [--snapshot PATH] [--no-color]
  coderim-preview path | version | help | doctor
  coderim-preview claude-connect [--replace-statusline]
  coderim-preview claude-disconnect
  coderim-preview claude-status
  coderim-preview claude-session-start

Local usage is scoped to This PC. The separate Claude helper handles status-line commands.
doctor reports local snapshot health without names, logins, paths or requests.";
