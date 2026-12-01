use std::{path::Path, sync::LazyLock};

use anyhow::{Context, Result};
use itertools::Itertools;
use regex::Regex;
use shell_quote::Sh;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\{(?:[+*sfr]*[0-9,.\-]*|q(?::s?[0-9,.\-]+)?|fzf:(?:query|action|prompt)|[+*]?f?nf?)\}",
    )
    .unwrap()
});

pub fn call_actions(actions: impl IntoIterator<Item = String>) {
    println!(
        "{}",
        actions
            .into_iter()
            .filter(|action| !action.is_empty())
            .join("+")
    );
}

pub fn helper_command(config: &Path, debug: bool) -> Result<String> {
    let exe = std::env::current_exe()?;
    let quote = |path: &Path| {
        let quoted =
            String::from_utf8(Sh::quote_vec(path)).context("invalid UTF-8 command path")?;
        // Shell quoting does not prevent fzf from expanding placeholders in paths.
        Ok::<_, anyhow::Error>(PLACEHOLDER.replace_all(&quoted, r"\$0").into_owned())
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
