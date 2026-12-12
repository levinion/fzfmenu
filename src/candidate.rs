use std::{fs, io, path::Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Deserialize, Serialize)]
pub struct Candidate {
    pub plugin: String,
    pub item: Map<String, Value>,
}

impl Candidate {
    pub fn read(path: &Path, cleanup: bool) -> Result<Vec<Self>> {
        let contents = fs::read_to_string(path);
        if cleanup {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).context("cannot remove fzf candidate file");
                }
            }
        }
        let contents = contents.context("cannot read fzf candidate file")?;
        contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).context("invalid fzfmenu candidate JSON"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::Candidate;

    fn write_candidates(path: &std::path::Path) {
        let candidate = json!({"plugin": "json", "item": {"name": "alice"}});
        fs::write(path, format!("{candidate}\n")).unwrap();
    }

    #[test]
    fn read_without_cleanup_preserves_file() {
        let file = tempfile::NamedTempFile::new().unwrap();
        write_candidates(file.path());
        let candidates = Candidate::read(file.path(), false).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].plugin, "json");
        assert_eq!(candidates[0].item["name"], "alice");
        assert!(file.path().exists());
    }

    #[test]
    fn read_with_cleanup_removes_file() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().to_owned();
        write_candidates(&path);
        let candidates = Candidate::read(&path, true).unwrap();
        assert_eq!(candidates.len(), 1);
        assert!(!path.exists());
    }
}
