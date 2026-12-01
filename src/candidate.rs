use std::{fs, path::Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Deserialize, Serialize)]
pub struct Candidate {
    pub plugin: String,
    pub item: Map<String, Value>,
}

impl Candidate {
    pub fn read(path: &Path) -> Result<Vec<Self>> {
        let contents = fs::read_to_string(path);
        let cleanup = fs::remove_file(path);
        let contents = contents.context("cannot read fzf candidate file")?;
        cleanup.context("cannot remove fzf candidate file")?;
        contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).context("invalid fzfmenu candidate JSON"))
            .collect()
    }
}
