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

use crate::{app::App, candidate::Candidate};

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
    #[clap(name = "_controller", hide = true)]
    Controller,
    #[clap(name = "_picker", hide = true)]
    Picker,
    #[clap(name = "_runner", hide = true)]
    Runner {
        selected: Option<String>,
        #[arg(long)]
        cleanup: bool,
    },
    #[clap(name = "_preview", hide = true)]
    Preview { selected: Option<String> },
    #[clap(name = "_key", hide = true)]
    Key {
        key: String,
        selected: Option<String>,
    },
}

fn read_candidates(selected: Option<&str>, cleanup: bool) -> Result<Vec<Candidate>> {
    Ok(selected
        .filter(|path| !path.is_empty())
        .map(|path| Candidate::read(Path::new(path), cleanup))
        .transpose()?
        .unwrap_or_default())
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let debug = cli.debug || env::var("FZFMENU_DEBUG").is_ok_and(|value| value == "1");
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
                SubCommand::Picker => App::new(cli.config)?.run_picker(&query()?, debug),
                SubCommand::Runner { selected, cleanup } => {
                    let candidates = read_candidates(selected.as_deref(), cleanup)?;
                    if candidates.is_empty() {
                        Ok(())
                    } else {
                        App::new(cli.config)?.run_runner(candidates)
                    }
                }
                SubCommand::Preview { selected } => {
                    let candidates = read_candidates(selected.as_deref(), false)?;
                    if candidates.is_empty() {
                        Ok(())
                    } else {
                        App::new(cli.config)?.run_preview(candidates)
                    }
                }
                SubCommand::Key { key, selected } => {
                    let selected_path = selected
                        .as_deref()
                        .filter(|path| !path.is_empty())
                        .map(PathBuf::from);
                    let candidates = read_candidates(selected.as_deref(), false)?;
                    if candidates.is_empty() {
                        Ok(())
                    } else {
                        App::new(cli.config)?.run_key(&key, candidates, selected_path.as_deref())
                    }
                }
                SubCommand::Controller => {
                    let state_file = env::var_os("FZFMENU_STATE_FILE")
                        .filter(|value| !value.is_empty())
                        .map(PathBuf::from);
                    App::new(cli.config)?.run_controller(&query()?, state_file.as_deref())
                }
            }?;
            Ok(ExitCode::SUCCESS)
        }
        None => App::new(cli.config)?.run(cli.extra_args, debug),
    }
}
