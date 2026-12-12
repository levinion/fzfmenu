use std::path::Path;

use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use shell_quote::Sh;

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

/// Whether `inner` (the text between `{` and `}`) matches fzf's placeholder
/// syntax, e.g. `q`, `1`, `+1`, `f1`, `+f1`, `n`, `+n` or `fzf:query`.
fn is_placeholder(inner: &str) -> bool {
    // fzf:{query,action,prompt}
    if matches!(inner, "fzf:query" | "fzf:action" | "fzf:prompt") {
        return true;
    }
    // q, optionally followed by `:` and a range such as `1`, `s1` or `1,3`.
    if inner == "q" {
        return true;
    }
    if let Some(range) = inner.strip_prefix("q:") {
        let range = range.strip_prefix('s').unwrap_or(range);
        return !range.is_empty()
            && range
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b',' | b'.' | b'-'));
    }
    // [+*sfr]*[0-9,.-]* (this also matches the empty placeholder)
    let bytes = inner.as_bytes();
    let mut index = 0;
    while index < bytes.len() && matches!(bytes[index], b'+' | b'*' | b's' | b'f' | b'r') {
        index += 1;
    }
    while index < bytes.len()
        && (bytes[index].is_ascii_digit() || matches!(bytes[index], b',' | b'.' | b'-'))
    {
        index += 1;
    }
    if index == bytes.len() {
        return true;
    }
    // [+*]?f?n?f?
    let mut rest = inner;
    if let Some(stripped) = rest.strip_prefix('+').or_else(|| rest.strip_prefix('*')) {
        rest = stripped;
    }
    if let Some(stripped) = rest.strip_prefix('f') {
        rest = stripped;
    }
    if let Some(stripped) = rest.strip_prefix('n') {
        rest = stripped;
    }
    if let Some(stripped) = rest.strip_prefix('f') {
        rest = stripped;
    }
    rest.is_empty()
}

fn escape_placeholders(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut escaped = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{'
            && let Some(end) = bytes[index + 1..]
                .iter()
                .position(|&b| b == b'}')
                .map(|end| index + 1 + end)
            && is_placeholder(&text[index + 1..end])
        {
            escaped.push('\\');
            escaped.push_str(&text[index..=end]);
            index = end + 1;
            continue;
        }
        let character = text[index..].chars().next().unwrap();
        escaped.push(character);
        index += character.len_utf8();
    }
    escaped
}

pub fn helper_command(config: &Path, debug: bool) -> Result<String> {
    let exe = std::env::current_exe()?;
    let quote = |path: &Path| {
        let quoted =
            String::from_utf8(Sh::quote_vec(path)).context("invalid UTF-8 command path")?;
        // Shell quoting does not prevent fzf from expanding placeholders in paths.
        Ok::<_, anyhow::Error>(escape_placeholders(&quoted))
    };
    Ok(format!(
        "{} --config {}{}",
        quote(&exe)?,
        quote(config)?,
        if debug { " --debug" } else { "" },
    ))
}

pub fn with_candidate_file(command: &str, multiple: bool) -> String {
    // fzf does not quote file placeholders. Read the path literally, then pass one quoted argument.
    let mut delimiter = "FZFMENU_FILE".to_owned();
    let tmpdir = std::env::temp_dir().to_string_lossy().into_owned();
    while tmpdir.contains(&delimiter) {
        delimiter.push('_');
    }
    let placeholder = if multiple { "{+f1}" } else { "{f1}" };
    format!(
        "fzfmenu_file=''\nwhile IFS= read -r line; do\nfzfmenu_file=\"$fzfmenu_file$line\n\"\ndone <<'{delimiter}'\n{placeholder}\n{delimiter}\n{command} \"${{fzfmenu_file%?}}\""
    )
}

pub fn reload(helper: &str) -> String {
    format!("reload({helper} _picker)")
}

pub fn change_border_label(label: impl AsRef<str>) -> String {
    format!("change-border-label({})", label.as_ref())
}

pub fn prepare_actions(actions: Vec<String>, helper: &str) -> Vec<String> {
    actions
        .into_iter()
        .map(|source| rewrite_action(&source, helper))
        .collect()
}

fn rewrite_action(source: &str, helper: &str) -> String {
    let Some(index) = source.find(|c: char| !c.is_ascii_lowercase() && c != '-') else {
        return source.to_owned();
    };
    let (name, argument) = source.split_at(index);
    if name == "bind" {
        return rewrite_bind(argument, helper).unwrap_or_else(|| source.to_owned());
    }
    let command = match argument.as_bytes()[0] {
        b':' => Some(&argument[1..]),
        b'(' => argument[1..].strip_suffix(')'),
        b'[' => argument[1..].strip_suffix(']'),
        b'{' => argument[1..].strip_suffix('}'),
        b'<' => argument[1..].strip_suffix('>'),
        delimiter @ (b'~' | b'!' | b'@' | b'#' | b'$' | b'%' | b'^' | b'&' | b'*' | b';' | b'/'
        | b'|') => argument[1..].strip_suffix(delimiter as char),
        _ => None,
    };
    let Some(command) = command else {
        return source.to_owned();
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
        return source.to_owned();
    }
    // Encoding keeps arbitrary shell syntax out of fzf's action and placeholder parsers.
    let command = STANDARD.encode(command);
    // {q} lets fzf run commands even without a highlighted item.
    format!(
        "{name}(: {{q}}; {})",
        with_candidate_file(&format!("{helper} _runner --command {command}"), false)
    )
}

fn rewrite_bind(argument: &str, helper: &str) -> Option<String> {
    let inner = argument.strip_prefix('(')?.strip_suffix(')')?;
    let bindings = split_top_level(inner, ',')
        .iter()
        .map(|binding| {
            let Some((key, chain)) = binding.split_once(':') else {
                return (*binding).to_owned();
            };
            let rewritten = split_top_level(chain, '+')
                .iter()
                .map(|action| rewrite_action(action, helper))
                .collect::<Vec<_>>()
                .join("+");
            format!("{key}:{rewritten}")
        })
        .collect::<Vec<_>>();
    Some(format!("bind({})", bindings.join(",")))
}

fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, character) in text.char_indices() {
        if character == separator && depth == 0 {
            parts.push(&text[start..index]);
            start = index + character.len_utf8();
            continue;
        }
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use base64::{Engine, engine::general_purpose::STANDARD};

    use super::{escape_placeholders, helper_command, prepare_actions};

    const HELPER: &str = "/bin/fzfmenu --config /tmp/config.toml";

    #[test]
    fn escapes_only_fzf_placeholders() {
        assert_eq!(
            escape_placeholders(
                "/tmp/{q}/{1}/{+1}/{f1}/{+f1}/{n}/{+n}/{fzf:query}/{name}/{foo}/{}"
            ),
            "/tmp/\\{q}/\\{1}/\\{+1}/\\{f1}/\\{+f1}/\\{n}/\\{+n}/\\{fzf:query}/{name}/{foo}/\\{}"
        );
        assert_eq!(
            escape_placeholders("/{q:1}/{q:s1,3}"),
            "/\\{q:1}/\\{q:s1,3}"
        );
        assert_eq!(escape_placeholders("/plain/path"), "/plain/path");
        assert_eq!(escape_placeholders("/unclosed/{q"), "/unclosed/{q");
    }

    #[test]
    fn helper_command_escapes_spaces_and_placeholders_in_paths() {
        let config = PathBuf::from("/tmp/fzfmenu test/{1}/{q}/config.toml");
        let command = helper_command(&config, false).unwrap();
        assert!(command.contains("tmp/fzfmenu"), "{command}");
        assert!(command.contains("test/"), "{command}");
        assert!(command.contains(r"\{1}"), "{command}");
        assert!(command.contains(r"\{q}"), "{command}");
        assert!(!command.contains(" {1}"), "{command}");
        assert!(!command.contains("/{q}/"), "{command}");
    }

    #[test]
    fn prepare_actions_rewrites_shell_actions_with_supported_delimiters() {
        for source in ["execute(echo hi)", "execute[echo hi]", "execute:echo hi"] {
            let prepared = prepare_actions(vec![source.to_owned()], HELPER);
            assert_eq!(prepared.len(), 1);
            assert!(
                prepared[0].starts_with("execute(: {q}; "),
                "{}",
                prepared[0]
            );
            assert!(
                prepared[0].contains("_runner --command ZWNobyBoaQ=="),
                "{}",
                prepared[0]
            );
        }
    }

    #[test]
    fn prepare_actions_passes_non_shell_actions_through() {
        let actions = vec![
            "abort".to_owned(),
            "change-header(hello)".to_owned(),
            "toggle-preview".to_owned(),
        ];
        assert_eq!(prepare_actions(actions.clone(), HELPER), actions);
    }

    #[test]
    fn prepare_actions_rewrites_bind_nested_shell_actions() {
        let prepared = prepare_actions(
            vec!["bind(ctrl-y:execute(echo $FZFMENU_ITEM))".to_owned()],
            HELPER,
        );
        let encoded = STANDARD.encode("echo $FZFMENU_ITEM");
        let action = &prepared[0];
        assert!(
            action.starts_with("bind(ctrl-y:execute(: {q}; "),
            "{action}"
        );
        assert!(action.contains(&encoded), "{action}");
        assert!(action.ends_with("\"))"), "{action}");
    }

    #[test]
    fn prepare_actions_rewrites_bind_chains_and_multiple_bindings() {
        let prepared = prepare_actions(
            vec!["bind(ctrl-y:execute(echo hi)+abort,ctrl-r:reload(echo hi))".to_owned()],
            HELPER,
        );
        let action = &prepared[0];
        assert!(
            action.starts_with("bind(ctrl-y:execute(: {q}; "),
            "{action}"
        );
        assert!(action.contains("+abort,ctrl-r:reload(: {q}; "), "{action}");
        assert!(action.ends_with("\"))"), "{action}");
    }
}
