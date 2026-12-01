use std::{
    collections::HashSet,
    env,
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Command, ExitCode},
};

use anyhow::{Context, Result, ensure};
use vipera::Configuration;

use crate::{
    api::{call_actions, change_border_label, helper_command, reload, with_candidate_file},
    candidate::Candidate,
    plugin::Plugin,
};

#[derive(serde::Deserialize)]
pub struct App {
    #[serde(default)]
    pub plugins: Vec<Plugin>,
    #[serde(skip)]
    config: PathBuf,
}

impl vipera::Configuration for App {
    fn vipera() -> Result<vipera::Vipera> {
        let vipera = vipera::Vipera::new();
        if let Ok(path) = std::env::var("FZFMENU_CONFIG_PATH") {
            let path = PathBuf::from(path);
            let vipera = vipera
                .set_config_name(
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .context(format!("Invalid config path: {:?}", path))?,
                )?
                .add_config_path(
                    path.parent()
                        .context(format!("Invalid config path: {:?}", path))?
                        .to_str()
                        .unwrap(),
                )?;
            Ok(vipera)
        } else {
            let vipera = vipera
                .set_config_name("config.toml")?
                .add_config_path("$HOME/.config/fzfmenu")?
                .add_config_path("/etc/fzfmenu")?;
            Ok(vipera)
        }
    }
}

impl App {
    pub fn new(config: Option<PathBuf>) -> Result<Self> {
        let load = || {
            let mut app = Self::read_in_config()?;
            let mut names = HashSet::new();
            ensure!(
                app.plugins.iter().all(|plugin| names.insert(&plugin.name)),
                "plugin names must be unique"
            );
            app.config = Self::get_config_file()?.canonicalize()?;
            Ok(app)
        };
        let Some(path) = config else {
            return load();
        };
        let path = path.to_str().context("invalid config path")?;
        let previous = env::var_os("FZFMENU_CONFIG_PATH");
        unsafe { env::set_var("FZFMENU_CONFIG_PATH", path) };
        let app = load();
        unsafe {
            match previous {
                Some(path) => env::set_var("FZFMENU_CONFIG_PATH", path),
                None => env::remove_var("FZFMENU_CONFIG_PATH"),
            }
        }
        app
    }

    pub fn run(self, mut args: Vec<String>, debug: bool) -> Result<ExitCode> {
        let helper = helper_command(&self.config, debug)?;
        args.extend(
            [
                "--delimiter=\\t",
                "--with-nth=2..",
                "--with-shell=sh -c",
                "--bind",
                &format!("start,change:transform({helper} _controller)"),
                "--bind",
                &format!(
                    "enter:become({})",
                    with_candidate_file(&format!("{helper} _runner"), true)
                ),
            ]
            .map(|s| s.to_owned()),
        );
        let status = Command::new("fzf")
            .args(args)
            .env("FZF_DEFAULT_COMMAND", ":")
            .status()
            .context("cannot start fzf")?;
        let code = status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1));
        Ok(ExitCode::from(code as u8))
    }

    pub fn run_picker(self, query: &str, debug: bool) -> Result<()> {
        if let Some(plugin) = self.matching_plugin(query) {
            plugin.run_picker(query, debug)?;
        }
        Ok(())
    }

    pub fn run_runner(self, candidates: Vec<Candidate>) -> Result<()> {
        let Some(first) = candidates.first() else {
            return Ok(());
        };
        ensure!(
            candidates
                .iter()
                .all(|candidate| candidate.plugin == first.plugin),
            "selected candidates belong to different plugins"
        );
        let plugin = self
            .plugins
            .iter()
            .find(|plugin| plugin.name == first.plugin)
            .with_context(|| format!("unknown candidate plugin {:?}", first.plugin))?;
        if let Some(command) = &plugin.runner {
            for candidate in candidates {
                Plugin::run_command(command, Some(&candidate.item), plugin.background)?;
            }
        }
        Ok(())
    }

    pub fn run_controller(self, query: &str, border_label: &str, debug: bool) -> Result<()> {
        let helper = helper_command(&self.config, debug)?;
        let previous = self
            .plugins
            .iter()
            .find(|plugin| border_label == format!(" {} ", plugin.name));
        let plugin = self.matching_plugin(query);
        let switching = previous.map(|plugin| &plugin.name) != plugin.map(|plugin| &plugin.name);
        let refresh = switching || plugin.is_some_and(|plugin| plugin.dynamic);
        let mut plugin_actions = vec![];

        if switching {
            if let Some(last) = previous {
                plugin_actions.extend(last.on_leave(query)?);
            }
            if let Some(plugin) = plugin {
                plugin_actions.extend(plugin.on_enter(query)?);
            }
        }
        if refresh && let Some(plugin) = plugin {
            plugin_actions.extend(plugin.on_reload(query)?);
        }

        let mut actions = Plugin::prepare_actions(plugin_actions, &helper);
        if refresh {
            actions.push(change_border_label(plugin.map_or_else(
                || "".to_owned(),
                |plugin| format!(" {} ", plugin.name),
            )));
            actions.push(reload(&helper));
        }
        if !actions.is_empty() {
            call_actions(actions);
        }
        Ok(())
    }

    fn matching_plugin(&self, query: &str) -> Option<&Plugin> {
        self.plugins
            .iter()
            .filter(|plugin| query.starts_with(&plugin.prefix))
            .max_by_key(|plugin| plugin.prefix.len())
    }
}
