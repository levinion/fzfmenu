use std::{
    fmt,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use colored::Colorize;
use serde_json::{Map, Value};

use crate::candidate::Candidate;

fn replace_fields(template: &str, item: &Map<String, Value>) -> String {
    let bytes = template.as_bytes();
    let mut result = String::with_capacity(template.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{' {
            let mut end = index + 1;
            let found = loop {
                if end >= bytes.len() {
                    break None;
                }
                match bytes[end] {
                    b'}' => break Some(end),
                    b'{' => break None,
                    _ => end += 1,
                }
            };
            if let Some(end) = found.filter(|end| *end > index + 1) {
                match item.get(&template[index + 1..end]) {
                    Some(Value::String(value)) => result.push_str(value),
                    Some(value) => result.push_str(&value.to_string()),
                    None => result.push_str(&template[index..=end]),
                }
                index = end + 1;
                continue;
            }
        }
        let character = template[index..].chars().next().unwrap();
        result.push(character);
        index += character.len_utf8();
    }
    result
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
            cmd.process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            cmd.spawn()
                .context("cannot spawn background candidate command")?;
            return Ok(());
        }
        let status = cmd.status()?;
        ensure!(status.success(), "candidate command exited with {status}");
        Ok(())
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
                .collect::<Vec<_>>()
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use serde_json::{Map, json};

    use super::{Plugin, replace_fields};

    fn item() -> Map<String, serde_json::Value> {
        json!({"name": "alice", "count": 42, "ratio": 1.5, "enabled": true})
            .as_object()
            .unwrap()
            .clone()
    }

    #[test]
    fn replace_fields_handles_string_number_and_bool_values() {
        assert_eq!(
            replace_fields("hello {name} {count} {ratio} {enabled}", &item()),
            "hello alice 42 1.5 true"
        );
    }

    #[test]
    fn replace_fields_preserves_missing_and_unclosed_placeholders() {
        assert_eq!(replace_fields("{missing}", &item()), "{missing}");
        assert_eq!(replace_fields("open {name", &item()), "open {name");
        assert_eq!(replace_fields("{}", &item()), "{}");
        assert_eq!(replace_fields("{{name}}", &item()), "{alice}");
        assert_eq!(replace_fields("no fields", &item()), "no fields");
    }

    #[test]
    fn background_run_command_returns_without_waiting() {
        let started = Instant::now();
        Plugin::run_command("sleep 5", None, true).unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "background command blocked for {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn foreground_run_command_reports_failure() {
        let error = Plugin::run_command("exit 7", None, false).unwrap_err();
        assert!(
            error.to_string().contains("candidate command exited"),
            "{error}"
        );
    }
}
