//! Whether the assistant of this PC may read the shop's data, and how.
//!
//! Until someone accepts it, it may not: no data tool is offered to the model. The choice belongs
//! to this PC (it is where the key and the conversations are), so it is a file beside the
//! database, not a setting of the shop, which would travel to every PC.

use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::local_server::error::{LocalError, LocalResult};

const FILE: &str = "assistant.access.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataAccess {
    /// The model sees the conversation and nothing of the shop.
    #[default]
    Off,
    /// The model reads the data with placeholders for what is about a person.
    Protected,
    /// The model reads the data as it is.
    Full,
}

impl DataAccess {
    pub fn name(self) -> &'static str {
        match self {
            DataAccess::Off => "off",
            DataAccess::Protected => "protected",
            DataAccess::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    #[serde(default)]
    pub level: DataAccess,
    /// When the level was last chosen.
    #[serde(default)]
    pub chosen_at: Option<String>,
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// What was chosen. A file that cannot be read counts as nothing chosen.
pub fn load(data_dir: &Path) -> Access {
    std::fs::read(path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn store(data_dir: &Path, level: DataAccess) -> LocalResult<Access> {
    let access = Access { level, chosen_at: Some(Utc::now().to_rfc3339()) };
    let bytes = serde_json::to_vec_pretty(&access).map_err(|e| LocalError::Internal(e.into()))?;
    std::fs::write(path(data_dir), bytes).map_err(|e| LocalError::Internal(e.into()))?;
    Ok(access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_read_until_someone_says_so() {
        let dir = std::env::temp_dir().join(format!("motodesk-access-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir).level, DataAccess::Off);
        store(&dir, DataAccess::Protected).unwrap();
        assert_eq!(load(&dir).level, DataAccess::Protected);
        std::fs::write(dir.join(FILE), b"{\"level\":\"everything\"}").unwrap();
        assert_eq!(load(&dir).level, DataAccess::Off);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
