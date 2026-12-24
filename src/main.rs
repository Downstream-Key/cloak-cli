//! `cloak` starts programs with a team's secrets, without writing them to disk.

mod agent;
mod api;
mod env_file;
mod hide;
mod login;
mod program;
mod project;
mod ui;

use std::ffi::OsString;
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::api::{Api, Saved, Workspace};
use crate::project::{Environment, FILE, Place, Project, is_id};
use crate::ui::{Style, paint};

/// Run programs with secrets from Cloak
#[derive(Parser)]
#[command(name = "cloak", version)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Sign in this computer
    Login {
        /// Only print the address to open
        #[arg(long)]
        no_browser: bool,
    },
    /// Sign out this computer
    Logout,
    /// Choose the workspace and environment for this folder
    Setup {
        /// Name or id of the workspace, instead of choosing it
        #[arg(short, long)]
        workspace: Option<String>,
        /// Environment, instead of choosing it. Also as dev, stg or prod
        #[arg(short, long = "env", value_name = "ENVIRONMENT")]
        environment: Option<Environment>,
    },
    /// Start a program with secrets
    Run {
        #[command(flatten)]
        from: From,
        /// What Cloak gave an AI to start one program. Hides the values in what it prints
        #[arg(long, conflicts_with_all = ["workspace", "environment"])]
        pass: Option<String>,
        /// Program and its arguments, after --
        #[arg(last = true, required = true)]
        program: Vec<OsString>,
    },
    /// List secrets by name
    Secrets {
        #[command(flatten)]
        at: At,
    },
    /// Print a secret's value
    Get {
        #[command(flatten)]
        at: At,
        name: String,
    },
    /// Set secrets, as NAME=VALUE or typed in
    ///
    /// In development they are set only for you. Add --env dev to set them for everyone.
    Set {
        #[command(flatten)]
        at: At,
        /// With only a name, the value is typed in or read from standard input
        #[arg(required = true, value_name = "NAME[=VALUE]")]
        secrets: Vec<String>,
    },
    /// Import secrets from a .env file
    ///
    /// In development they are imported only for you. Add --env dev to import them for
    /// everyone.
    Import {
        #[command(flatten)]
        at: At,
        #[arg(default_value = ".env")]
        file: PathBuf,
    },
}

/// Together they replace this folder's `cloak.toml`, so scripts and agents never need one.
#[derive(Args)]
struct From {
    /// Name or id of the workspace to use instead of this folder's. Needs --env
    #[arg(short, long, requires = "place")]
    workspace: Option<String>,
    /// Environment to use instead of this folder's. Also as dev, stg or prod
    #[arg(short, long = "env", value_name = "ENVIRONMENT", group = "place")]
    environment: Option<Environment>,
}

/// For everything but starting programs, which always get their own values with the rest.
#[derive(Args)]
struct At {
    #[command(flatten)]
    from: From,
    /// Only your own values for development, also where this folder uses another environment
    #[arg(long, group = "place")]
    mine: bool,
}

impl At {
    /// In development that's someone's own, unless they named the environment. Nobody should
    /// change what the whole team uses by leaving something out.
    fn place(&self, api: &Api) -> Result<Place> {
        let From {
            workspace,
            environment,
        } = &self.from;
        let project = From {
            workspace: workspace.clone(),
            environment: if self.mine {
                Some(Environment::Development)
            } else {
                *environment
            },
        }
        .project(api)?;
        let own = environment.is_none() && project.environment == Environment::Development;
        Ok(Place { project, own })
    }
}

impl From {
    fn project(&self, api: &Api) -> Result<Project> {
        if let (Some(wanted), Some(environment)) = (&self.workspace, self.environment) {
            let workspace = if is_id(wanted) {
                wanted.clone()
            } else {
                named(&api.me()?.workspaces, wanted)?.id.clone()
            };
            return Ok(Project {
                workspace,
                environment,
            });
        }
        let mut project = Project::find(&std::env::current_dir()?)?;
        if let Some(environment) = self.environment {
            project.environment = environment;
        }
        Ok(project)
    }
}

fn main() -> ExitCode {
    let done = match Cli::parse().action {
        Action::Login { no_browser } => login::login(!no_browser),
        Action::Logout => login::logout(),
        Action::Setup {
            workspace,
            environment,
        } => setup(workspace.as_deref(), environment),
        Action::Run {
            from,
            pass,
            program,
        } => match run(&from, pass.as_deref(), &program) {
            Ok(code) => return code,
            Err(error) => Err(error),
        },
        Action::Secrets { at } => list(&at),
        Action::Get { at, name } => get(&at, &name),
        Action::Set { at, secrets } => set(&at, &secrets),
        Action::Import { at, file } => import(&at, &file),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !error.is::<ui::Canceled>() {
                ui::failure(format!("{error:#}"));
            }
            ExitCode::FAILURE
        }
    }
}

/// Always asks for what wasn't given, even when there's only one answer.
fn setup(wanted: Option<&str>, environment: Option<Environment>) -> Result<()> {
    let folder = std::env::current_dir()?;
    let mut workspaces = login::signed_in()?.me()?.workspaces;
    workspaces.retain(|workspace| !workspace.suspended);
    if workspaces.is_empty() {
        bail!("You are not in a workspace. Create one on the website first.");
    }
    let asks = wanted.is_none() || environment.is_none();
    if asks && !(*ui::FANCY && io::stdin().is_terminal()) {
        bail!("Choose with --workspace and --env where there is no terminal to ask in.");
    }
    if asks {
        ui::start("Cloak setup");
    }
    // What this folder has now is where the lists start.
    let now = Project::find(&folder).ok();
    let workspace = if let Some(wanted) = wanted {
        named(&workspaces, wanted)?
    } else {
        let start = workspaces
            .iter()
            .position(|w| now.as_ref().is_some_and(|now| now.workspace == w.id));
        let options: Vec<_> = workspaces
            .iter()
            .map(|w| (w.name.clone(), Style::Violet))
            .collect();
        &workspaces[ui::pick("Workspace", &options, start.unwrap_or_default())?]
    };
    let environment = if let Some(environment) = environment {
        if !workspace.has(environment) {
            bail!(
                "You do not have access to {environment} in {}. Contact a workspace owner or admin.",
                workspace.name
            );
        }
        environment
    } else {
        let mut all = Environment::value_variants().to_vec();
        all.retain(|environment| workspace.has(*environment));
        let start = all
            .iter()
            .position(|e| now.as_ref().is_some_and(|now| now.environment == *e));
        let options: Vec<_> = all.iter().map(|e| (e.title(), e.style())).collect();
        all[ui::pick("Environment", &options, start.unwrap_or_default())?]
    };
    Project {
        workspace: workspace.id.clone(),
        environment,
    }
    .save(&folder)?;
    let linked = format!(
        "Linked to {}, {}. Saved in {FILE}",
        paint(Style::Bold, &workspace.name),
        paint(environment.style(), environment)
    );
    if asks {
        ui::end(format!("{} {linked}", paint(Style::Green, "✓")));
    } else {
        ui::success(linked);
    }
    Ok(())
}

fn named<'a>(workspaces: &'a [Workspace], wanted: &str) -> Result<&'a Workspace> {
    let mut found = workspaces
        .iter()
        .filter(|w| w.id == wanted || w.name == wanted);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => bail!("You are not in a workspace called {wanted}."),
        _ => bail!("Several workspaces are called {wanted}. Use its id instead."),
    }
}

fn run(from: &From, pass: Option<&str>, program: &[OsString]) -> Result<ExitCode> {
    // All or nothing: without its secrets the program doesn't start at all.
    let values = if let Some(pass) = pass {
        Api::new(None)?.values_for(pass)?
    } else {
        let api = login::signed_in()?;
        api.values(&from.project(&api)?)?
    };
    let [name, arguments @ ..] = program else {
        bail!("Give a program to run");
    };
    let mut command = program::command(name);
    command
        .args(arguments)
        .env_remove(login::TOKEN_VARIABLE)
        .envs(&values);
    let started = if pass.is_some() {
        hide::run(&mut command, &values)
    } else {
        start(&mut command)
    };
    let error = match started {
        Ok(code) => return Ok(code),
        Err(error) => error,
    };
    ui::failure(format!("Could not start {}: {error}", name.display()));
    // What a shell answers with too.
    Ok(ExitCode::from(if error.kind() == io::ErrorKind::NotFound {
        127
    } else {
        126
    }))
}

/// Becomes the program, so it gets signals like Ctrl+C itself. Only returns if it can't.
#[cfg(unix)]
fn start(command: &mut Command) -> io::Result<ExitCode> {
    use std::os::unix::process::CommandExt;
    Err(command.exec())
}

#[cfg(not(unix))]
fn start(command: &mut Command) -> io::Result<ExitCode> {
    let status = command.status()?;
    let code = status.code().unwrap_or(1);
    std::process::exit(code)
}

fn list(at: &At) -> Result<()> {
    let api = login::signed_in()?;
    let mut secrets = api.secrets(&at.place(&api)?)?;
    secrets.retain(|secret| secret.is_own || !at.mine);
    if secrets.is_empty() {
        // Not among the names, for whatever reads those.
        eprintln!("No secrets. Add one with `cloak set` or `cloak import`.");
    }
    for secret in secrets {
        let name = &secret.name;
        match (*ui::FANCY, secret.is_set) {
            (true, true) if secret.is_own && !at.mine => {
                let only = paint(Style::Grey, "(only you)");
                println!("{} {name} {only}", paint(Style::Green, "●"));
            }
            (true, true) => println!("{} {name}", paint(Style::Green, "●")),
            (true, false) => println!("{}", paint(Style::Grey, format!("○ {name}   no value"))),
            (false, true) => println!("{name}"),
            (false, false) => println!("{name}  (no value)"),
        }
    }
    Ok(())
}

/// The value programs get: someone's own, or else the shared one, if they may read it.
fn get(at: &At, name: &str) -> Result<()> {
    let api = login::signed_in()?;
    let mut place = at.place(&api)?;
    loop {
        let secrets = api.secrets(&place)?;
        let Some(secret) = secrets.iter().find(|s| s.name == name && s.is_set) else {
            bail!("{name} has no value in {}.", place.project.environment);
        };
        if let Some(version) = secret.version {
            println!("{}", api.value(&place, secret, version)?);
            return Ok(());
        }
        if at.mine {
            bail!("You have no value of your own for {name}.");
        }
        if !place.own {
            bail!(
                "{name} is a shared value. Programs get it from `cloak run`, but you cannot read it."
            );
        }
        place.own = false;
    }
}

/// Where values ended up, in words.
fn where_to(place: &Place, saved: &Saved) -> String {
    let environment = place.project.environment;
    let only = if place.own || saved.is_personal {
        " (only you)"
    } else {
        ""
    };
    paint(environment.style(), format!("{environment}{only}")).to_string()
}

fn set(at: &At, secrets: &[String]) -> Result<()> {
    let api = login::signed_in()?;
    let place = at.place(&api)?;
    let values = match secrets {
        [name] if !name.contains('=') => vec![(name.clone(), read_value(name)?)],
        _ => secrets
            .iter()
            .map(|secret| secret.split_once('='))
            .map(|parts| parts.map(|(name, value)| (name.to_owned(), value.to_owned())))
            .collect::<Option<_>>()
            // Without repeating it: the part that's wrong may well be a value.
            .context("Write several secrets as NAME=VALUE NAME=VALUE.")?,
    };
    let saved = api.set(&place, &values)?;
    let (changed, to) = (saved.changed, where_to(&place, &saved));
    match &values[..] {
        [(name, _)] => {
            let name = paint(Style::Bold, name);
            let is = if changed == 0 { "unchanged" } else { "set" };
            ui::success(format!("{name} is {is} in {to}"));
        }
        _ => ui::success(format!(
            "Set {} secrets in {to}, {changed} changed",
            values.len()
        )),
    }
    Ok(())
}

fn import(at: &At, file: &Path) -> Result<()> {
    let api = login::signed_in()?;
    let place = at.place(&api)?;
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("Could not read {}", file.display()))?;
    let values = env_file::parse(&text);
    if values.is_empty() {
        bail!("{} contains no secrets.", file.display());
    }
    let saved = api.set(&place, &values)?;
    ui::success(format!(
        "Imported {} to {}, {} changed",
        match values.len() {
            1 => "1 secret".to_owned(),
            count => format!("{count} secrets"),
        },
        where_to(&place, &saved),
        saved.changed
    ));
    Ok(())
}

/// For values that shouldn't stay in the shell's history. An empty one is more likely a
/// slip, or a script with nothing to say, than meant.
fn read_value(name: &str) -> Result<String> {
    let value = if io::stdin().is_terminal() {
        rpassword::prompt_password(format!("Value of {name}: "))
            .context("Could not read the value")?
    } else {
        read_input()?
    };
    if value.is_empty() {
        bail!("No value given, so nothing was changed. For an empty value, use {name}= instead.");
    }
    Ok(value)
}

fn read_input() -> Result<String> {
    let mut value = String::new();
    io::stdin()
        .read_to_string(&mut value)
        .context("Could not read the value")?;
    // Commands end what they print with a new line that isn't part of it.
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    Ok(value)
}
