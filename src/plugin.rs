use std::{
    collections::BTreeMap,
    env, fmt,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use colored::Colorize;
use serde_json::{Map, Value};

use crate::{
    api::{bind_keys, preview_action, unbind_keys},
    candidate::Candidate,
};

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

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn lookup_field<'a>(item: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    let mut current = None;
    for (depth, part) in key.split('.').enumerate() {
        current = if depth == 0 {
            item.get(part)
        } else {
            current.and_then(|value| match value {
                Value::Object(object) => object.get(part),
                Value::Array(array) => part
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| array.get(index)),
                _ => None,
            })
        };
        current?;
    }
    current
}

pub fn render_command(
    template: &str,
    item: Option<&Map<String, Value>>,
    query: Option<&str>,
) -> String {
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
                let key = &template[index + 1..end];
                let replacement = if key == "query"
                    && let Some(query) = query
                {
                    Some(sh_quote(query))
                } else if let Some(item) = item {
                    lookup_field(item, key).map(|value| {
                        let text: String = match value {
                            Value::String(value) => value.clone(),
                            value => value.to_string(),
                        };
                        sh_quote(&text)
                    })
                } else {
                    None
                };
                match replacement {
                    Some(replacement) => result.push_str(&replacement),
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

fn parse_picker_output(stdout: &[u8]) -> Result<Vec<Map<String, Value>>> {
    if let Ok(items) = serde_json::from_slice(stdout) {
        return Ok(items);
    }
    let text = std::str::from_utf8(stdout)?;
    let mut items = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.is_empty() {
            items.push(serde_json::from_str(line)?);
        }
    }
    Ok(items)
}

fn parse_delimited_lines(
    stdout: &str,
    fields: &[String],
    delimiter: Option<&str>,
) -> Vec<(String, Map<String, Value>)> {
    let mut lines = Vec::new();
    for line in stdout.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts: Vec<&str> = match delimiter {
            Some(delimiter) => line.splitn(fields.len(), delimiter).collect(),
            None => {
                let mut parts = Vec::new();
                let mut rest = line.trim_start_matches([' ', '\t']);
                for _ in 1..fields.len() {
                    match rest.find([' ', '\t']) {
                        Some(index) => {
                            parts.push(&rest[..index]);
                            rest = rest[index..].trim_start_matches([' ', '\t']);
                        }
                        None => break,
                    }
                }
                parts.push(rest.trim());
                parts
            }
        };
        while parts.len() < fields.len() {
            parts.push("");
        }
        let mut item = Map::new();
        for (field, value) in fields.iter().zip(parts) {
            item.insert(field.clone(), Value::String(value.to_owned()));
        }
        lines.push((line.to_owned(), item));
    }
    lines
}

#[derive(serde::Deserialize)]
pub struct Plugin {
    pub name: String,
    pub description: Option<String>,
    pub prefix: String,
    pub picker: String,
    pub fields: Option<Vec<String>>,
    pub delimiter: Option<String>,
    pub format: Option<String>,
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
    #[serde(default)]
    pub keys: BTreeMap<String, KeyAction>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub enum KeyMode {
    #[default]
    #[serde(rename = "silent", alias = "Silent")]
    Silent,
    #[serde(rename = "execute", alias = "Execute")]
    Execute,
    #[serde(rename = "become", alias = "Become")]
    Become,
    #[serde(rename = "reload", alias = "Reload")]
    Reload,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
pub enum KeyAction {
    Command(String),
    Detailed {
        command: String,
        #[serde(default)]
        mode: KeyMode,
        #[serde(default)]
        background: bool,
    },
}

impl KeyAction {
    pub fn command(&self) -> &str {
        match self {
            Self::Command(command) => command,
            Self::Detailed { command, .. } => command,
        }
    }

    pub fn mode(&self) -> KeyMode {
        match self {
            Self::Command(_) => KeyMode::Silent,
            Self::Detailed { mode, .. } => *mode,
        }
    }

    pub fn background(&self) -> bool {
        match self {
            Self::Command(_) => false,
            Self::Detailed { background, .. } => *background,
        }
    }
}

impl Plugin {
    pub fn run_picker(&self, query: &str, debug: bool) -> Result<()> {
        let query = query
            .strip_prefix(&self.prefix)
            .context("invalid picker query")?;
        let command = render_command(&self.picker, None, Some(query));
        let output = Command::new("sh")
            .env("FZFMENU_QUERY", query)
            .env("FZFMENU_ITEM", "")
            .args(["-c", &command])
            .stderr(Stdio::inherit())
            .output()?;
        ensure!(
            output.status.success(),
            "picker for {} exited with {}",
            self.name,
            output.status
        );
        let entries: Vec<(Option<String>, Map<String, Value>)> = if let Some(fields) = &self.fields
        {
            let text = std::str::from_utf8(&output.stdout)
                .with_context(|| format!("picker for {} must output UTF-8", self.name))?;
            parse_delimited_lines(text, fields, self.delimiter.as_deref())
                .into_iter()
                .map(|(raw, item)| (Some(raw), item))
                .collect()
        } else {
            parse_picker_output(&output.stdout)
                .with_context(|| {
                    format!(
                        "picker for {} must output a JSON object array or JSONL objects",
                        self.name
                    )
                })?
                .into_iter()
                .map(|item| (None, item))
                .collect()
        };
        for (raw, item) in entries {
            let display = self.display_text(&item, raw.as_deref(), debug)?;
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

    fn display_text(
        &self,
        item: &Map<String, Value>,
        raw: Option<&str>,
        debug: bool,
    ) -> Result<String> {
        if debug {
            return Ok(serde_json::to_string(item)?);
        }
        if let Some(format) = &self.format {
            return Ok(replace_fields(format, item).replace(['\r', '\n', '\t', '\0'], " "));
        }
        match raw {
            Some(raw) => Ok(raw.replace(['\r', '\n', '\t', '\0'], " ")),
            None => Ok(serde_json::to_string(item)?.replace(['\r', '\n', '\t', '\0'], " ")),
        }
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
        cmd.env("FZFMENU_ITEM", item)
            .env("FZFMENU_QUERY", env::var("FZF_QUERY").unwrap_or_default())
            .args(["-c", command]);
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

    pub fn run_template(
        &self,
        template: &str,
        candidate: &Candidate,
        background: bool,
    ) -> Result<()> {
        let query = env::var("FZF_QUERY").ok();
        let command = render_command(template, Some(&candidate.item), query.as_deref());
        Self::run_command(&command, Some(&candidate.item), background)
    }

    pub fn run_preview(&self, candidate: &Candidate) -> Result<()> {
        let Some(preview) = &self.preview else {
            return Ok(());
        };
        self.run_template(preview, candidate, false)
    }

    pub fn run_key(&self, key: &str, candidate: &Candidate) -> Result<Option<KeyMode>> {
        let Some(action) = self.keys.get(key) else {
            return Ok(None);
        };
        let mode = action.mode();
        self.run_template(action.command(), candidate, action.background())?;
        Ok(Some(mode))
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
        if self.preview.is_some() {
            actions.push(preview_action());
            actions.push("show-preview".to_owned());
        }
        if !self.keys.is_empty() {
            actions.push(bind_keys(
                self.keys.iter().map(|(key, action)| (key.as_str(), action)),
            ));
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
        if !self.keys.is_empty() {
            actions.push(unbind_keys(self.keys.keys().map(String::as_str)));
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

    use super::{
        KeyAction, KeyMode, Plugin, parse_delimited_lines, parse_picker_output, render_command,
        replace_fields, sh_quote,
    };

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

    #[test]
    fn sh_quote_escapes_spaces_quotes_and_substitutions() {
        assert_eq!(sh_quote("plain"), "'plain'");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("a'b"), r#"'a'\''b'"#);
        assert_eq!(sh_quote("$(touch pwned)"), "'$(touch pwned)'");
        assert_eq!(sh_quote(""), "''");
    }

    #[test]
    fn render_command_substitutes_fields_nested_fields_and_query() {
        let item = json!({
            "name": "alice smith",
            "pid": 42,
            "user": {"name": "o'brien"},
            "tags": ["one", "two"],
        })
        .as_object()
        .unwrap()
        .clone();
        assert_eq!(
            render_command("kill -9 -- {pid}", Some(&item), None),
            "kill -9 -- '42'"
        );
        assert_eq!(
            render_command("echo {name} {user.name} {tags.1}", Some(&item), None),
            r#"echo 'alice smith' 'o'\''brien' 'two'"#
        );
        assert_eq!(
            render_command("echo {query}", Some(&item), Some("a b")),
            "echo 'a b'"
        );
        assert_eq!(
            render_command("echo {missing} {user.missing} {query}", Some(&item), None),
            "echo {missing} {user.missing} {query}"
        );
    }

    #[test]
    fn parse_picker_output_accepts_json_array() {
        let items = parse_picker_output(br#"[{"name":"one"},{"name":"two"}]"#).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["name"], "one");
        assert_eq!(items[1]["name"], "two");
        assert!(parse_picker_output(b"[]").unwrap().is_empty());
    }

    #[test]
    fn parse_picker_output_accepts_jsonl_and_rejects_invalid_output() {
        let items = parse_picker_output(b"{\"name\":\"one\"}\n\n{\"name\":\"two\"}\n").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["name"], "two");
        assert!(parse_picker_output(b"[1]").is_err());
        assert!(parse_picker_output(b"not json").is_err());
    }

    #[test]
    fn keys_deserialize_plain_and_detailed_forms() {
        let plugin: Plugin = serde_json::from_value(json!({
            "name": "json",
            "prefix": "j ",
            "picker": "true",
            "format": "{name}",
            "preview": "printf preview",
            "keys": {
                "ctrl-y": "echo plain",
                "ctrl-d": {"command": "echo detailed", "mode": "become", "background": true},
                "ctrl-r": {"command": "echo reload", "mode": "Reload"}
            }
        }))
        .unwrap();
        let plain = &plugin.keys["ctrl-y"];
        assert!(matches!(plain, KeyAction::Command(command) if command == "echo plain"));
        assert_eq!(plain.mode(), KeyMode::Silent);
        assert!(!plain.background());
        let detailed = &plugin.keys["ctrl-d"];
        assert_eq!(detailed.command(), "echo detailed");
        assert_eq!(detailed.mode(), KeyMode::Become);
        assert!(detailed.background());
        assert_eq!(plugin.keys["ctrl-r"].mode(), KeyMode::Reload);
    }

    #[test]
    fn on_enter_binds_keys_and_shows_preview_on_leave_unbinds_and_hides() {
        let plugin: Plugin = serde_json::from_value(json!({
            "name": "json",
            "prefix": "j ",
            "picker": "true",
            "format": "{name}",
            "preview": "printf preview",
            "keys": {"ctrl-y": "echo plain"}
        }))
        .unwrap();
        let entered = plugin.on_enter("j query").unwrap();
        assert!(
            entered.iter().any(|a| a.contains("_preview")),
            "{entered:?}"
        );
        assert!(entered.iter().any(|a| a == "show-preview"), "{entered:?}");
        assert!(
            entered
                .iter()
                .any(|a| a.starts_with("bind(ctrl-y:execute-silent(")),
            "{entered:?}"
        );
        let left = plugin.on_leave("j query").unwrap();
        assert!(left.iter().any(|a| a == "hide-preview"), "{left:?}");
        assert!(left.iter().any(|a| a == "unbind(ctrl-y)"), "{left:?}");
    }

    fn fields(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn parse_delimited_lines_splits_on_whitespace_with_remainder_in_last_field() {
        let lines = parse_delimited_lines(
            "1234  /usr/bin/firefox --new-window\n",
            &fields(&["pid", "command"]),
            None,
        );
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, "1234  /usr/bin/firefox --new-window");
        assert_eq!(lines[0].1["pid"], "1234");
        assert_eq!(lines[0].1["command"], "/usr/bin/firefox --new-window");

        let lines = parse_delimited_lines(
            "  1\tuser  root shell\n",
            &fields(&["id", "name", "rest"]),
            None,
        );
        assert_eq!(lines[0].1["id"], "1");
        assert_eq!(lines[0].1["name"], "user");
        assert_eq!(lines[0].1["rest"], "root shell");
    }

    #[test]
    fn parse_delimited_lines_supports_single_column() {
        let lines = parse_delimited_lines("  /tmp/some file.txt  \n", &fields(&["path"]), None);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].1["path"], "/tmp/some file.txt");
    }

    #[test]
    fn parse_delimited_lines_splits_on_custom_delimiter() {
        let lines = parse_delimited_lines("a\tb\tc\td\n", &fields(&["x", "y", "z"]), Some("\t"));
        assert_eq!(lines[0].1["x"], "a");
        assert_eq!(lines[0].1["y"], "b");
        assert_eq!(lines[0].1["z"], "c\td");

        let lines =
            parse_delimited_lines("one:two:three:four\n", &fields(&["x", "y", "z"]), Some(":"));
        assert_eq!(lines[0].1["z"], "three:four");
    }

    #[test]
    fn parse_delimited_lines_skips_blank_lines_and_pads_missing_columns() {
        let lines = parse_delimited_lines("\n  \nonly\n\n", &fields(&["a", "b", "c"]), None);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].1["a"], "only");
        assert_eq!(lines[0].1["b"], "");
        assert_eq!(lines[0].1["c"], "");

        let lines = parse_delimited_lines("a:b\n", &fields(&["x", "y", "z"]), Some(":"));
        assert_eq!(lines[0].1["z"], "");
    }

    #[test]
    fn display_text_defaults_to_raw_line_without_format_and_json_for_json_items() {
        let fields_plugin: Plugin = serde_json::from_value(json!({
            "name": "text",
            "prefix": "t ",
            "picker": "true",
            "fields": ["pid", "command"]
        }))
        .unwrap();
        assert!(fields_plugin.format.is_none());
        assert_eq!(
            fields_plugin
                .display_text(&item(), Some("1234\t/usr/bin/firefox"), false)
                .unwrap(),
            "1234 /usr/bin/firefox"
        );
        assert_eq!(
            fields_plugin
                .display_text(&item(), Some("1234 x"), true)
                .unwrap(),
            serde_json::to_string(&item()).unwrap()
        );

        let json_plugin: Plugin = serde_json::from_value(json!({
            "name": "json",
            "prefix": "j ",
            "picker": "true"
        }))
        .unwrap();
        assert_eq!(
            json_plugin.display_text(&item(), None, false).unwrap(),
            serde_json::to_string(&item()).unwrap()
        );

        let formatted_plugin: Plugin = serde_json::from_value(json!({
            "name": "json",
            "prefix": "j ",
            "picker": "true",
            "format": "{name}"
        }))
        .unwrap();
        assert_eq!(
            formatted_plugin
                .display_text(&item(), Some("raw"), false)
                .unwrap(),
            "alice"
        );
    }
}
