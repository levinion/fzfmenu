use std::{
    fmt,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::LazyLock,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use colored::Colorize;
use itertools::Itertools;
use regex::{Captures, Regex};
use serde_json::{Map, Value};

use crate::{api::with_candidate_file, candidate::Candidate};

static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^{}]+)\}").unwrap());

fn replace_fields(template: &str, item: &Map<String, Value>) -> String {
    FIELD
        .replace_all(template, |captures: &Captures<'_>| {
            match item.get(&captures[1]) {
                Some(Value::String(value)) => value.clone(),
                Some(value) => value.to_string(),
                None => captures[0].to_owned(),
            }
        })
        .into_owned()
}

#[derive(serde::Deserialize)]
pub struct Plugin {
    pub name: String,
    pub description: Option<String>,
    pub prefix: String,
    pub picker: String,
    pub format: String,
    pub runner: Option<String>,
    #[serde(default)]
    pub dynamic: bool,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub on_enter: Vec<String>,
    #[serde(default)]
    pub on_reload: Vec<String>,
    #[serde(default)]
    pub on_leave: Vec<String>,
    pub on_enter_script: Option<String>,
    pub on_reload_script: Option<String>,
    pub on_leave_script: Option<String>,
    // helper
    pub preview: Option<String>,
    #[serde(default)]
    pub multiple: bool,
}

impl Plugin {
    pub fn run_picker(&self, query: &str, debug: bool) -> Result<()> {
        let query = query
            .strip_prefix(&self.prefix)
            .context("invalid picker query")?;
        let output = Command::new("sh")
            .env("FZFMENU_QUERY", query)
            .args(["-c", &self.picker])
            .stderr(Stdio::inherit())
            .output()?;
        ensure!(
            output.status.success(),
            "picker for {} exited with {}",
            self.name,
            output.status
        );
        let items: Vec<Map<String, Value>> = serde_json::from_slice(&output.stdout)
            .with_context(|| format!("picker for {} must output a JSON object array", self.name))?;
        for item in items {
            let display = if debug {
                serde_json::to_string(&item)?
            } else {
                replace_fields(&self.format, &item).replace(['\r', '\n', '\t', '\0'], " ")
            };
            let candidate = Candidate {
                plugin: self.name.clone(),
                item,
            };
            println!(
                "{}\t{}{display}",
                serde_json::to_string(&candidate)?,
                self.prefix
            );
        }
        Ok(())
    }

    pub fn run_command(
        command: &str,
        item: Option<&Map<String, Value>>,
        background: bool,
    ) -> Result<()> {
        let item = item
            .map(serde_json::to_string)
            .transpose()?
            .unwrap_or_default();
        let mut cmd = Command::new("sh");
        cmd.env("FZFMENU_ITEM", item).args(["-c", command]);
        if background {
            cmd.process_group(0);
        }
        let status = cmd.status()?;
        ensure!(status.success(), "candidate command exited with {status}");
        Ok(())
    }

    pub fn prepare_actions(actions: Vec<String>, helper: &str) -> Vec<String> {
        actions
            .into_iter()
            .map(|source| {
                let Some(index) = source.find(|c: char| !c.is_ascii_lowercase() && c != '-') else {
                    return source;
                };
                let (name, argument) = source.split_at(index);
                let command = match argument.as_bytes()[0] {
                    b':' => Some(&argument[1..]),
                    b'(' => argument[1..].strip_suffix(')'),
                    b'[' => argument[1..].strip_suffix(']'),
                    b'{' => argument[1..].strip_suffix('}'),
                    b'<' => argument[1..].strip_suffix('>'),
                    delimiter @ (b'~' | b'!' | b'@' | b'#' | b'$' | b'%' | b'^' | b'&' | b'*'
                    | b';' | b'/' | b'|') => argument[1..].strip_suffix(delimiter as char),
                    _ => None,
                };
                let Some(command) = command else {
                    return source;
                };
                let shell = matches!(
                    name,
                    "execute"
                        | "execute-silent"
                        | "become"
                        | "reload"
                        | "reload-sync"
                        | "preview"
                        | "change-preview"
                        | "transform"
                ) || name.starts_with("transform-")
                    || name.starts_with("bg-transform");
                if !shell || command.is_empty() {
                    return source;
                }
                // Encoding keeps arbitrary shell syntax out of fzf's action and placeholder parsers.
                let command = STANDARD.encode(command);
                // {q} lets fzf run commands even without a highlighted item.
                format!(
                    "{name}(: {{q}}; {})",
                    with_candidate_file(&format!("{helper} _runner --command {command}"), false)
                )
            })
            .collect()
    }

    fn hook_actions(
        &self,
        script: Option<&str>,
        actions: &[String],
        query: &str,
    ) -> Result<Vec<String>> {
        let mut result = if let Some(script) = script {
            let output = Command::new("sh")
                .env("FZFMENU_QUERY", query)
                .args(["-c", script])
                .stderr(Stdio::inherit())
                .output()?;
            ensure!(
                output.status.success(),
                "hook script for {} exited with {}",
                self.name,
                output.status
            );
            String::from_utf8(output.stdout)
                .context("hook script output must be UTF-8")?
                .lines()
                .map(str::to_owned)
                .collect_vec()
        } else {
            vec![]
        };
        result.extend_from_slice(actions);
        Ok(result)
    }

    pub fn on_enter(&self, query: &str) -> Result<Vec<String>> {
        let query = query
            .strip_prefix(&self.prefix)
            .context("invalid plugin query")?;
        let mut actions =
            self.hook_actions(self.on_enter_script.as_deref(), &self.on_enter, query)?;
        if let Some(preview) = &self.preview {
            actions.push(format!("change-preview({preview})"));
            actions.push("show-preview".to_owned());
        }
        if self.multiple {
            actions.push("change-multi".to_owned());
        }
        Ok(actions)
    }

    pub fn on_reload(&self, query: &str) -> Result<Vec<String>> {
        let query = query
            .strip_prefix(&self.prefix)
            .context("invalid plugin query")?;
        self.hook_actions(self.on_reload_script.as_deref(), &self.on_reload, query)
    }

    pub fn on_leave(&self, query: &str) -> Result<Vec<String>> {
        // Switching plugins can remove the old prefix from the query entirely.
        let query = query.strip_prefix(&self.prefix).unwrap_or("");
        let mut actions =
            self.hook_actions(self.on_leave_script.as_deref(), &self.on_leave, query)?;
        if self.preview.is_some() {
            actions.push("hide-preview".to_owned());
        }
        if self.multiple {
            actions.push("change-multi(0)".to_owned());
        }
        Ok(actions)
    }
}

impl fmt::Display for Plugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name_line = format!(
            "{:<20} {:<20}",
            self.name.bold().blue(),
            format!("`{}`", self.prefix).green()
        );
        if let Some(desc) = &self.description {
            write!(f, "{}{}", name_line, desc.truecolor(150, 150, 150))
        } else {
            write!(f, "{}", name_line)
        }
    }
}
