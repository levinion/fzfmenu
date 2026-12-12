mod api;
mod app;
mod candidate;
mod plugin;

use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::{app::App, candidate::Candidate, plugin::Plugin};

#[derive(Parser)]
struct Cli {
    #[arg(short, long)]
    list_plugins: bool,
    #[arg(short, long)]
    version: bool,
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,
    #[arg(
        long,
        global = true,
        help = "Display raw JSON candidates instead of formatted text"
    )]
    debug: bool,
    #[clap(subcommand)]
    subcommand: Option<SubCommand>,
    #[arg(allow_hyphen_values = true, num_args = 0..)]
    extra_args: Vec<String>,
}

#[derive(Subcommand)]
enum SubCommand {
    #[clap(name = "_picker", hide = true)]
    Picker,
    #[clap(name = "_runner", hide = true)]
    Runner {
        selected: Option<String>,
        #[arg(long)]
        command: Option<String>,
        #[arg(long)]
        cleanup: bool,
    },
    #[clap(name = "_controller", hide = true)]
    Controller,
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    if cli.version {
        println!("fzfmenu {}", env!("CARGO_PKG_VERSION"));
        return Ok(ExitCode::SUCCESS);
    }
    if cli.list_plugins {
        let app = App::new(cli.config)?;
        for plugin in &app.plugins {
            println!("{}", plugin);
        }
        return Ok(ExitCode::SUCCESS);
    }
    match cli.subcommand {
        Some(subcommand) => {
            let query = || env::var("FZF_QUERY").context("missing FZF_QUERY");
            match subcommand {
                SubCommand::Picker => App::new(cli.config)?.run_picker(&query()?, cli.debug),
                SubCommand::Runner {
                    selected,
                    command,
                    cleanup,
                } => {
                    let candidates = selected
                        .as_deref()
                        .filter(|path| !path.is_empty())
                        .map(|path| Candidate::read(Path::new(path), cleanup))
                        .transpose()?
                        .unwrap_or_default();
                    match command {
                        Some(command) => {
                            let command = String::from_utf8(STANDARD.decode(command)?)
                                .context("command must be UTF-8")?;
                            Plugin::run_command(
                                &command,
                                candidates.first().map(|candidate| &candidate.item),
                                false,
                            )
                        }
                        None if candidates.is_empty() => Ok(()),
                        None => App::new(cli.config)?.run_runner(candidates),
                    }
                }
                SubCommand::Controller => {
                    let state_file = env::var_os("FZFMENU_STATE_FILE")
                        .filter(|value| !value.is_empty())
                        .map(PathBuf::from);
                    App::new(cli.config)?.run_controller(
                        &query()?,
                        state_file.as_deref(),
                        cli.debug,
                    )
                }
            }?;
            Ok(ExitCode::SUCCESS)
        }
        None => App::new(cli.config)?.run(cli.extra_args, cli.debug),
    }
}
