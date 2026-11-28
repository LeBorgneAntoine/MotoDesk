//! Whether the assistant of this PC may read the shop's data, and how.
//!
//! Nothing at all is sent until an administrator has chosen, having read what leaves the PC; they
//! may choose that the model reads none of the data, or turn the assistant off. The choice belongs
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    #[serde(default)]
    pub level: DataAccess,
    /// `false`: the assistant of this PC sends nothing.
    #[serde(default = "on")]
    pub enabled: bool,
    /// When this was last chosen; `None`: never, and nothing may be sent yet.
    #[serde(default)]
    pub chosen_at: Option<String>,
}

fn on() -> bool {
    true
}

impl Default for Access {
    fn default() -> Self {
        Self { level: DataAccess::Off, enabled: true, chosen_at: None }
    }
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

pub fn store(data_dir: &Path, level: DataAccess, enabled: bool) -> LocalResult<Access> {
    let access = Access { level, enabled, chosen_at: Some(Utc::now().to_rfc3339()) };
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
        assert_eq!(load(&dir).chosen_at, None);
        store(&dir, DataAccess::Protected, true).unwrap();
        assert_eq!(load(&dir).level, DataAccess::Protected);
        assert!(load(&dir).chosen_at.is_some() && load(&dir).enabled);
        store(&dir, DataAccess::Off, false).unwrap();
        assert!(!load(&dir).enabled);
        std::fs::write(dir.join(FILE), b"{\"level\":\"everything\"}").unwrap();
        assert_eq!(load(&dir).level, DataAccess::Off);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
