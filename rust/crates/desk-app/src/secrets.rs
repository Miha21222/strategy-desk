//! The TradingView sessionid, in the OS credential store (Windows Credential
//! Manager through `keyring`: service `strategy-desk`, key `tv_session`).
//!
//! Only `has_tv_session` ever leaves this module towards the UI. The value
//! goes to exactly two places: the macro env of a chat / scheduled run, and
//! the `session_check` task — both through the environment, never argv, and
//! never a log. Tests use [`MemoryStore`]; nothing here writes a real secret
//! in a test.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SERVICE: &str = "strategy-desk";
pub const TV_SESSION: &str = "tv_session";

#[derive(Debug, thiserror::Error)]
#[error("credential store: {0}")]
pub struct SecretError(pub String);

/// A place secrets live. `get` = `Ok(None)` when nothing is stored.
pub trait SecretStore: Send + Sync + fmt::Debug {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// The OS store. On Windows the Credential Manager; elsewhere keyring's own
/// default (no platform backend is compiled in off Windows).
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new() -> Self {
        Self {
            service: SERVICE.into(),
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, key).map_err(|e| SecretError(e.to_string()))
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringStore")
            .field("service", &self.service)
            .finish()
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.entry(key)?
            .set_password(value)
            .map_err(|e| SecretError(e.to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }
}

/// In-memory store for tests (and a desk without a credential store).
#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, String>>,
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemoryStore(..)")
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self
            .map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.into(), value.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        Ok(())
    }
}

/// Test seam: `DESK_TEST_SECRETS=file` makes a headless run read its secrets
/// from `<data>/test-secrets.json` instead of the Credential Manager — but
/// only when the data dir is ALSO overridden (`DESK_DATA_DIR`) and is not
/// the platform one. A normal run (Task Scheduler, a double click) sets
/// neither, so it always gets the OS store. The binary-level tests need this
/// because off Windows keyring has no backend, and on the owner's PC the
/// real Credential Manager holds his real sessionid.
pub const TEST_SECRETS_ENV: &str = "DESK_TEST_SECRETS";
pub const TEST_SECRETS_FILE: &str = "test-secrets.json";

/// Where the test store lives, or `None` = use the OS store. Pure:
/// `env` = the value of [`TEST_SECRETS_ENV`], `data_override` = the
/// overridden data dir, `real` = the platform data dir.
pub fn test_store_file(
    env: Option<&std::ffi::OsStr>,
    data_override: Option<&Path>,
    real: Option<&Path>,
) -> Option<PathBuf> {
    if env? != "file" {
        return None;
    }
    let data = data_override?;
    let same = |a: &Path, b: &Path| {
        a == b
            || matches!(
                (std::fs::canonicalize(a), std::fs::canonicalize(b)),
                (Ok(x), Ok(y)) if x == y
            )
    };
    if real.is_some_and(|r| same(data, r)) {
        return None;
    }
    Some(data.join(TEST_SECRETS_FILE))
}

/// The store of a headless run: the test file store when
/// [`test_store_file`] allows it, else the OS store.
pub fn store_for_run(data_override: Option<&Path>) -> Box<dyn SecretStore> {
    match test_store_file(
        std::env::var_os(TEST_SECRETS_ENV).as_deref(),
        data_override,
        crate::paths::default_data_dir().as_deref(),
    ) {
        Some(file) => Box::new(FileStore { file }),
        None => Box::new(KeyringStore::new()),
    }
}

/// Plain JSON `{key: value}` on disk. TESTS ONLY (see [`TEST_SECRETS_ENV`]):
/// nothing but [`store_for_run`] builds one, and only under the test seam.
pub struct FileStore {
    file: PathBuf,
}

impl FileStore {
    fn read(&self) -> Result<serde_json::Map<String, serde_json::Value>, SecretError> {
        match std::fs::read(&self.file) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| SecretError(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }

    fn write(&self, m: &serde_json::Map<String, serde_json::Value>) -> Result<(), SecretError> {
        let dir = self
            .file
            .parent()
            .ok_or_else(|| SecretError("no folder".into()))?;
        let bytes = serde_json::to_vec(m).map_err(|e| SecretError(e.to_string()))?;
        crate::vault_write::atomic_write(dir, TEST_SECRETS_FILE, &bytes)
            .map(drop)
            .map_err(|e| SecretError(e.to_string()))
    }
}

impl fmt::Debug for FileStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never the values; the name says loudly which store a run used.
        write!(f, "FileStore(TEST, {})", self.file.display())
    }
}

impl SecretStore for FileStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self
            .read()?
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_owned))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        let mut m = self.read()?;
        m.insert(key.into(), value.into());
        self.write(&m)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        let mut m = self.read()?;
        if m.remove(key).is_some() {
            self.write(&m)?;
        }
        Ok(())
    }
}

/// The sessionid, trimmed; `None` when absent or unreadable.
///
/// Every value read is registered with the journal's redactor first, so it
/// can never reach a journal line, whatever logs it later.
pub fn tv_session(store: &dyn SecretStore) -> Option<String> {
    let v = match store.get(TV_SESSION) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(store = ?store, error = %e, "secrets: cannot read the sessionid");
            None
        }
    };
    let v = v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(s) = v.as_deref() {
        crate::journal::set_secrets(&[s]);
    }
    v
}

pub fn has_tv_session(store: &dyn SecretStore) -> bool {
    tv_session(store).is_some()
}

/// Store a pasted sessionid after the shape check of `macro_env`.
pub fn set_tv_session(store: &dyn SecretStore, value: &str) -> Result<(), SecretError> {
    let v = value.trim();
    crate::journal::set_secrets(&[v]);
    if !crate::macro_env::looks_like_session_id(v) {
        return Err(SecretError("not a sessionid".into()));
    }
    store.set(TV_SESSION, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_round_trip_on_a_memory_store() {
        let s = MemoryStore::default();
        assert!(!has_tv_session(&s));
        assert!(set_tv_session(&s, "short").is_err());
        set_tv_session(&s, "  a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4 ").unwrap();
        assert_eq!(
            tv_session(&s).as_deref(),
            Some("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4")
        );
        assert!(has_tv_session(&s));
        s.delete(TV_SESSION).unwrap();
        s.delete(TV_SESSION).unwrap();
        assert!(!has_tv_session(&s));
        assert_eq!(
            format!("{s:?}"),
            "MemoryStore(..)",
            "Debug never shows values"
        );
    }

    #[test]
    fn the_test_store_needs_the_env_and_an_overridden_data_dir() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        let tmp = d.path().join("tmp");
        std::fs::create_dir_all(&real).unwrap();
        let file = Some(std::ffi::OsStr::new("file"));
        // A normal run: no env, or no override, or the override IS the real dir.
        assert_eq!(test_store_file(None, Some(&tmp), Some(&real)), None);
        assert_eq!(test_store_file(file, None, Some(&real)), None);
        assert_eq!(test_store_file(file, Some(&real), Some(&real)), None);
        assert_eq!(
            test_store_file(file, Some(&real.join("..").join("real")), Some(&real)),
            None,
            "the real dir spelled another way is still the real dir"
        );
        assert_eq!(
            test_store_file(Some(std::ffi::OsStr::new("1")), Some(&tmp), Some(&real)),
            None,
            "only the exact value"
        );
        assert_eq!(
            test_store_file(file, Some(&tmp), Some(&real)),
            Some(tmp.join(TEST_SECRETS_FILE))
        );
        // Without the env the run gets the OS store.
        assert!(format!("{:?}", store_for_run(None)).starts_with("KeyringStore"));
    }

    #[test]
    fn the_file_store_round_trip_never_shows_a_value() {
        let d = tempfile::tempdir().unwrap();
        let s = FileStore {
            file: d.path().join(TEST_SECRETS_FILE),
        };
        assert!(!has_tv_session(&s));
        set_tv_session(&s, "testsessionnotreal0000").unwrap();
        assert_eq!(tv_session(&s).as_deref(), Some("testsessionnotreal0000"));
        assert!(!format!("{s:?}").contains("testsessionnotreal0000"));
        assert!(format!("{s:?}").contains("TEST"));
        s.delete(TV_SESSION).unwrap();
        s.delete(TV_SESSION).unwrap();
        assert!(!has_tv_session(&s));
    }
}
