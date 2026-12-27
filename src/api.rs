use crate::plugin::{KeyAction, KeyMode};

pub fn call_actions(actions: impl IntoIterator<Item = String>) {
    println!(
        "{}",
        actions
            .into_iter()
            .filter(|action| !action.is_empty())
            .collect::<Vec<_>>()
            .join("+")
    );
}

pub fn reload() -> String {
    r#"reload("$FZFMENU_EXE" _picker)"#.to_owned()
}

pub fn change_border_label(label: impl AsRef<str>) -> String {
    format!("change-border-label({})", label.as_ref())
}

pub fn with_candidate_file(command: &str, multiple: bool) -> String {
    // Use the raw (`r`) flag so fzf does not shell-quote the temp file path.
    // The quoted heredoc reads the path literally, then we pass it as one quoted argument.
    let mut delimiter = "FZFMENU_FILE".to_owned();
    let tmpdir = std::env::temp_dir().to_string_lossy().into_owned();
    while tmpdir.contains(&delimiter) {
        delimiter.push('_');
    }
    let placeholder = if multiple { "{+rf1}" } else { "{rf1}" };
    format!(
        "fzfmenu_file=''\nwhile IFS= read -r line; do\nfzfmenu_file=\"$fzfmenu_file$line\n\"\ndone <<'{delimiter}'\n{placeholder}\n{delimiter}\n{command} \"${{fzfmenu_file%?}}\""
    )
}

pub fn preview_action() -> String {
    format!(
        "change-preview({})",
        with_candidate_file(r#""$FZFMENU_EXE" _preview"#, false)
    )
}

pub fn bind_keys<'a>(keys: impl IntoIterator<Item = (&'a str, &'a KeyAction)>) -> String {
    let bindings = keys
        .into_iter()
        .map(|(key, action)| format!("{key}:{}", key_action(key, action.mode())))
        .collect::<Vec<_>>();
    if bindings.is_empty() {
        String::new()
    } else {
        format!("bind({})", bindings.join(","))
    }
}

pub fn unbind_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> String {
    let keys = keys.into_iter().collect::<Vec<_>>();
    if keys.is_empty() {
        String::new()
    } else {
        format!("unbind({})", keys.join(","))
    }
}

fn key_action(key: &str, mode: KeyMode) -> String {
    let command = with_candidate_file(&format!(r#""$FZFMENU_EXE" _key {key}"#), false);
    match mode {
        KeyMode::Silent => format!("execute-silent({command})"),
        KeyMode::Execute => format!("execute({command})"),
        KeyMode::Become => format!("become({command})"),
        KeyMode::Reload => format!("reload({command})"),
    }
}

#[cfg(test)]
mod tests {
    use crate::plugin::{KeyAction, KeyMode};

    use super::{bind_keys, preview_action, reload, unbind_keys};

    #[test]
    fn reload_uses_exe_from_environment() {
        assert_eq!(reload(), r#"reload("$FZFMENU_EXE" _picker)"#);
    }

    #[test]
    fn preview_action_uses_internal_preview_subcommand() {
        let action = preview_action();
        assert!(action.starts_with("change-preview("), "{action}");
        assert!(action.contains(r#""$FZFMENU_EXE" _preview"#), "{action}");
        assert!(action.contains("{rf1}"), "{action}");
        assert!(action.ends_with(')'), "{action}");
    }

    #[test]
    fn bind_keys_generates_mode_specific_actions() {
        let keys = [
            ("ctrl-y", KeyAction::Command("echo hi".to_owned())),
            (
                "ctrl-d",
                KeyAction::Detailed {
                    command: "echo bye".to_owned(),
                    mode: KeyMode::Become,
                    background: true,
                },
            ),
            (
                "ctrl-r",
                KeyAction::Detailed {
                    command: "echo reload".to_owned(),
                    mode: KeyMode::Reload,
                    background: false,
                },
            ),
        ];
        let bound = bind_keys(keys.iter().map(|(key, action)| (*key, action)));
        assert!(bound.starts_with("bind(ctrl-y:execute-silent("), "{bound}");
        assert!(bound.contains(r#""$FZFMENU_EXE" _key ctrl-y"#), "{bound}");
        assert!(bound.contains("),ctrl-d:become("), "{bound}");
        assert!(bound.contains(r#""$FZFMENU_EXE" _key ctrl-d"#), "{bound}");
        assert!(bound.contains("),ctrl-r:reload("), "{bound}");
        assert!(bound.ends_with("\"))"), "{bound}");
    }

    #[test]
    fn unbind_keys_generates_unbind_action() {
        assert_eq!(
            unbind_keys(["ctrl-y", "ctrl-d"].into_iter()),
            "unbind(ctrl-y,ctrl-d)"
        );
        assert_eq!(bind_keys([]), "");
        assert_eq!(unbind_keys([]), "");
    }
}
