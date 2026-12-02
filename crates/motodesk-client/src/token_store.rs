//! Where the session is kept between two runs.
//!
//! One file, `auth.store.json` in the app's data folder: a JSON object, one entry per key. The
//! session in it is sealed for the Windows account (see [`motodesk_core::seal`]): its tokens
//! cannot be read off the disk. A session an earlier version wrote as it is, is sealed the first
//! time it is read, so that nobody is signed out.

use std::path::{Path, PathBuf};

use motodesk_core::seal;
use serde_json::{Map, Value};

use crate::types::TokenBundle;

const FILE: &str = "auth.store.json";
const KEY: &str = "auth.session.v2";
/// Where earlier versions wrote the session, readable by anyone.
const PLAIN_KEY: &str = "auth.tokens.v1";

#[derive(Debug, Clone)]
pub struct TokenStore {
    path: PathBuf,
}

impl TokenStore {
    /// `data_dir` is the app's data folder (`%APPDATA%\com.motodesk.app`).
    pub fn in_dir(data_dir: &Path) -> Self {
        Self { path: data_dir.join(FILE) }
    }

    fn read(&self) -> Map<String, Value> {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Map<String, Value>>(&bytes).ok())
            .unwrap_or_default()
    }

    /// Replace the file in one step, so a crash mid-write cannot leave half a session.
    fn write(&self, map: &Map<String, Value>) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(map).unwrap_or_default())?;
        std::fs::rename(&tmp, &self.path)
    }

    pub fn load(&self) -> Option<TokenBundle> {
        let mut map = self.read();
        if let Some(plain) = map.remove(PLAIN_KEY) {
            if let Ok(tokens) = serde_json::from_value::<TokenBundle>(plain) {
                // Left as it is when it cannot be sealed: the session must not be lost.
                if let Some(sealed) = sealed(&tokens) {
                    self.put(map, sealed);
                }
                return Some(tokens);
            }
        }
        let opened = seal::open(map.get(KEY)?.as_str()?)?;
        serde_json::from_str(&opened).ok()
    }

    pub fn save(&self, tokens: &TokenBundle) {
        match sealed(tokens) {
            Some(sealed) => self.put(self.read(), sealed),
            None => {
                // Nothing readable is written. The session is in memory; the next start will
                // ask to sign in again.
                tracing::warn!("the system could not seal the session: it is not kept");
                self.clear();
            }
        }
    }

    /// Write the sealed session in the place of whatever session the file held.
    fn put(&self, mut map: Map<String, Value>, sealed: String) {
        map.remove(PLAIN_KEY);
        map.insert(KEY.into(), Value::String(sealed));
        if let Err(e) = self.write(&map) {
            tracing::warn!(error = %e, "could not save the session");
        }
    }

    pub fn clear(&self) {
        let mut map = self.read();
        let held = [KEY, PLAIN_KEY].map(|key| map.remove(key).is_some());
        if held.contains(&true) {
            if let Err(e) = self.write(&map) {
                tracing::warn!(error = %e, "could not forget the session");
            }
        }
    }
}

fn sealed(tokens: &TokenBundle) -> Option<String> {
    seal::seal(&serde_json::to_string(tokens).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> TokenBundle {
        serde_json::from_value(serde_json::json!({
            "access_token": "a", "access_expires_in": 900, "refresh_token": "r", "refresh_expires_in": 60,
            "user": { "id": "u", "email": "", "full_name": "Léa", "role": "admin", "created_at": "" }
        }))
        .unwrap()
    }

    #[test]
    fn a_session_is_found_again_and_other_keys_of_the_file_are_left_alone() {
        let dir = std::env::temp_dir().join(format!("motodesk_tokens_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), br#"{"something.else":42}"#).unwrap();

        let store = TokenStore::in_dir(&dir);
        assert!(store.load().is_none());
        store.save(&bundle());
        assert_eq!(store.load(), Some(bundle()));

        store.clear();
        assert!(store.load().is_none());
        let left: Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        assert_eq!(left, serde_json::json!({ "something.else": 42 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("motodesk_tokens_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn written(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(FILE)).unwrap()
    }

    /// Nobody is signed out by the change, and the readable copy does not stay.
    #[test]
    fn a_session_an_earlier_version_wrote_is_read_and_sealed() {
        let dir = folder();
        let plain = serde_json::json!({ "auth.tokens.v1": bundle(), "something.else": 42 });
        std::fs::write(dir.join(FILE), serde_json::to_vec(&plain).unwrap()).unwrap();

        let store = TokenStore::in_dir(&dir);
        assert_eq!(store.load(), Some(bundle()));
        let after: Value = serde_json::from_str(&written(&dir)).unwrap();
        assert!(after.get(PLAIN_KEY).is_none(), "{after}");
        assert!(after[KEY].is_string());
        assert_eq!(after["something.else"], 42);
        assert_eq!(store.load(), Some(bundle()), "and read again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn the_tokens_cannot_be_read_in_the_file() {
        let dir = folder();
        let secret: TokenBundle = serde_json::from_value(serde_json::json!({
            "access_token": "jeton-d-acces", "access_expires_in": 900, "refresh_token": "jeton-de-renouvellement",
            "refresh_expires_in": 60,
            "user": { "id": "u", "email": "lea@atelier.fr", "full_name": "Léa", "role": "admin", "created_at": "" }
        }))
        .unwrap();
        TokenStore::in_dir(&dir).save(&secret);
        let file = written(&dir);
        for readable in ["jeton-d-acces", "jeton-de-renouvellement", "lea@atelier.fr"] {
            assert!(!file.contains(readable), "{file}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file brought from another PC, or damaged: one signs in again.
    #[test]
    fn a_session_that_cannot_be_opened_is_no_session() {
        let dir = folder();
        std::fs::write(dir.join(FILE), br#"{"auth.session.v2":"dpapi:AAAA"}"#).unwrap();
        let store = TokenStore::in_dir(&dir);
        assert_eq!(store.load(), None);
        store.save(&bundle());
        assert_eq!(store.load(), Some(bundle()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
