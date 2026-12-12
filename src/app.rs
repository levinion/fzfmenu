use std::{
    collections::HashSet,
    env,
    fs::{self, File},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{self, Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use vipera::Vipera;

use crate::{
    api::{
        call_actions, change_border_label, helper_command, prepare_actions, reload,
        with_candidate_file,
    },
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

struct StateFileGuard {
    path: PathBuf,
}

impl StateFileGuard {
    fn create() -> Result<Self> {
        let directory = env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_dir())
            .unwrap_or_else(env::temp_dir);
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let path = directory.join(format!("fzfmenu-{}-{timestamp}.state", process::id()));
        File::create(&path).with_context(|| format!("cannot create state file {path:?}"))?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StateFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl App {
    pub fn new(config: Option<PathBuf>) -> Result<Self> {
        let explicit = config.or_else(|| {
            std::env::var_os("FZFMENU_CONFIG_PATH")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
        let vipera = match explicit {
            Some(path) => Vipera::new().set_config_file(path),
            None => Vipera::new()
                .set_config_name("config.toml")
                .add_xdg_config_path("fzfmenu")
                .add_config_path("/etc/fzfmenu"),
        };
        let loaded = vipera.load::<Self>()?;
        let mut app = loaded.value;
        let mut names = HashSet::new();
        ensure!(
            app.plugins.iter().all(|plugin| names.insert(&plugin.name)),
            "plugin names must be unique"
        );
        app.config = loaded
            .files
            .first()
            .context("no config file loaded")?
            .canonicalize()?;
        Ok(app)
    }

    pub fn run(self, mut args: Vec<String>, debug: bool) -> Result<ExitCode> {
        let state_file = StateFileGuard::create()?;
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
                    with_candidate_file(&format!("{helper} _runner --cleanup"), true)
                ),
            ]
            .map(|s| s.to_owned()),
        );
        let status = Command::new("fzf")
            .args(args)
            .env("FZF_DEFAULT_COMMAND", ":")
            .env("FZFMENU_STATE_FILE", state_file.path())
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

    pub fn run_controller(self, query: &str, state_file: Option<&Path>, debug: bool) -> Result<()> {
        let helper = helper_command(&self.config, debug)?;
        let previous_name = state_file
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|contents| contents.trim().to_owned())
            .filter(|name| !name.is_empty());
        let previous = previous_name
            .as_deref()
            .and_then(|name| self.plugins.iter().find(|plugin| plugin.name == name));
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
        if switching && let Some(path) = state_file {
            fs::write(path, plugin.map_or("", |plugin| plugin.name.as_str()))
                .with_context(|| format!("cannot write state file {path:?}"))?;
        }

        let mut actions = prepare_actions(plugin_actions, &helper);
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

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::{App, Plugin};

    fn plugin(name: &str, prefix: &str) -> Plugin {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "prefix": prefix,
            "picker": "true",
            "format": "{name}",
        }))
        .unwrap()
    }

    fn hooked_plugin(name: &str, prefix: &str, log: &std::path::Path) -> Plugin {
        let mut plugin = plugin(name, prefix);
        let script = |kind: &str| Some(format!("printf '{kind}{name}\\n' >> '{}'", log.display()));
        plugin.on_enter_script = script("enter");
        plugin.on_leave_script = script("leave");
        plugin.on_reload_script = script("reload");
        plugin
    }

    fn app(plugins: Vec<Plugin>, config: PathBuf) -> App {
        App { plugins, config }
    }

    #[test]
    fn matching_plugin_prefers_longest_prefix_and_falls_back_to_empty() {
        let app = app(
            vec![
                plugin("short", "a "),
                plugin("long", "a b "),
                plugin("fallback", ""),
            ],
            PathBuf::from("config.toml"),
        );
        assert_eq!(app.matching_plugin("a b c").unwrap().name, "long");
        assert_eq!(app.matching_plugin("a c").unwrap().name, "short");
        assert_eq!(app.matching_plugin("zzz").unwrap().name, "fallback");
    }

    #[test]
    fn matching_plugin_returns_none_without_match() {
        let only = app(vec![plugin("only", "a ")], PathBuf::from("config.toml"));
        assert!(only.matching_plugin("zzz").is_none());
        let empty = app(vec![], PathBuf::from("config.toml"));
        assert!(empty.matching_plugin("zzz").is_none());
    }

    #[test]
    fn run_controller_tracks_previous_plugin_in_state_file() {
        let directory = tempfile::tempdir().unwrap();
        let log = directory.path().join("hooks.log");
        let state = directory.path().join("fzfmenu.state");
        let config = directory.path().join("config.toml");
        let make_app = || {
            app(
                vec![
                    hooked_plugin("pluginA", "a ", &log),
                    hooked_plugin("pluginB", "b ", &log),
                ],
                config.clone(),
            )
        };

        // None -> pluginA (state file does not exist yet)
        make_app()
            .run_controller("a query", Some(&state), false)
            .unwrap();
        assert_eq!(fs::read_to_string(&state).unwrap(), "pluginA");
        // pluginA -> pluginB
        make_app()
            .run_controller("b query", Some(&state), false)
            .unwrap();
        assert_eq!(fs::read_to_string(&state).unwrap(), "pluginB");
        // pluginB -> None
        make_app()
            .run_controller("zzz", Some(&state), false)
            .unwrap();
        assert_eq!(fs::read_to_string(&state).unwrap(), "");
        // None -> None: no further hook activity
        make_app()
            .run_controller("zzz", Some(&state), false)
            .unwrap();

        assert_eq!(
            fs::read_to_string(&log).unwrap(),
            "enterpluginA\nreloadpluginA\nleavepluginA\nenterpluginB\nreloadpluginB\nleavepluginB\n"
        );
    }
}
