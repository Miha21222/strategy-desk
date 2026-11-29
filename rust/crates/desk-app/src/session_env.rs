//! The vault contract a Claude Code session gets — the ONE spelling, used by
//! the headless `run` (run.rs) and by every chat (chat/launch.rs): the macro
//! variables of `macro_env` (`MACRO_VAULT`, `MACRO_PYTHON`, `MACRO_CLAUDE`,
//! `TV_SESSIONID`, `TV_CDP_URL`, `PYTHONIOENCODING`), the venv's `Scripts`
//! (`bin`) in front of PATH, the provisioned runtime's cache locations, and
//! `DISABLE_AUTOUPDATER`.
//!
//! The sessionid is read from the credential store here, at spawn time, so
//! a cookie set a minute ago is in the next process. It goes into the
//! child's environment only: `secrets::tv_session` registers it with the
//! journal's redactor as it reads it, and nothing here logs a value.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use desk_core::settings::Settings;

use crate::macro_env::{macro_env, MacroEnvInput, Platform};
use crate::runtime::{runtime_env, tools_python, RuntimePaths};
use crate::secrets::{tv_session, SecretStore};

/// What [`build`] needs.
pub struct SessionEnvInput<'a> {
    pub vault: &'a Path,
    /// The claude binary that will be started (`MACRO_CLAUDE`).
    pub claude: &'a Path,
    pub settings: &'a Settings,
    pub runtime: &'a RuntimePaths,
    pub secrets: &'a dyn SecretStore,
    pub platform: Platform,
    /// This process's PATH as `(name, value)` (Windows spells it `Path`); the
    /// venv's `Scripts` goes in front of it. [`process_path`] in production.
    pub base_path: Option<(String, String)>,
}

/// The environment to put over the inherited one, and what it holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SessionEnv {
    pub env: BTreeMap<String, String>,
    pub has_tv_session: bool,
    /// The interpreter the vault tools get (`MACRO_PYTHON`); `None` = PATH's.
    pub python: Option<PathBuf>,
}

impl std::fmt::Debug for SessionEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Keys only: the values hold the cookie.
        f.debug_struct("SessionEnv")
            .field("keys", &self.env.keys().collect::<Vec<_>>())
            .field("has_tv_session", &self.has_tv_session)
            .field("python", &self.python)
            .finish()
    }
}

/// This process's PATH, whatever its spelling.
pub fn process_path() -> Option<(String, String)> {
    std::env::vars_os().find_map(|(k, v)| {
        let k = k.into_string().ok()?;
        k.eq_ignore_ascii_case("path")
            .then(|| Some((k, v.into_string().ok()?)))
            .flatten()
    })
}

/// Build the contract. `who` names the session in the journal ("run eu",
/// "chat <id>"). A missing sessionid is not an error here: a chat still
/// starts (the journal says so at warn); the headless run refuses itself.
pub fn build(i: &SessionEnvInput<'_>, who: &str) -> SessionEnv {
    let python =
        tools_python(i.runtime, &i.settings.tvmcp_path, i.platform).filter(|p| p.is_file());
    let session = tv_session(i.secrets);
    let input = MacroEnvInput {
        vault: i.vault.to_string_lossy().into_owned(),
        python: python
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        claude: i.claude.to_string_lossy().into_owned(),
        session_id: session.clone(),
        cdp_port: i.settings.cdp_port,
        platform: i.platform,
    };
    let mut env = macro_env(&input, i.base_path.clone());
    env.extend(runtime_env(i.runtime));
    env.insert("DISABLE_AUTOUPDATER".into(), "1".into());
    let out = SessionEnv {
        env,
        has_tv_session: session.is_some(),
        python,
    };
    tracing::info!(
        who,
        keys = ?out.env.keys().collect::<Vec<_>>(),
        has_tv_session = out.has_tv_session,
        python = ?out.python,
        cdp_port = i.settings.cdp_port,
        "session env: built"
    );
    if !out.has_tv_session {
        tracing::warn!(
            who,
            store = ?i.secrets,
            "session env: no TradingView sessionid stored, the vault tools run without TradingView data"
        );
    }
    if out.python.is_none() {
        tracing::warn!(who, "session env: no tools python (runtime not provisioned?), the vault tools use PATH's python");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{set_tv_session, MemoryStore};

    const COOKIE: &str = "s3ssionenvc00kie0000000000000000";

    fn venv_python(root: &Path, p: Platform) -> PathBuf {
        match p {
            Platform::Windows => root.join(".venv").join("Scripts").join("python.exe"),
            Platform::Posix => root.join(".venv").join("bin").join("python"),
        }
    }

    #[test]
    fn the_whole_contract_with_a_cookie_a_python_and_the_path() {
        let tvmcp = tempfile::tempdir().unwrap();
        let p = Platform::host();
        let py = venv_python(tvmcp.path(), p);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, b"").unwrap();
        let settings = Settings {
            tvmcp_path: tvmcp.path().to_string_lossy().into_owned(),
            cdp_port: 9333,
            ..Settings::default()
        };
        let rt = crate::runtime::resolve(
            Path::new("/nonexistent-data/py"),
            None,
            &settings.tvmcp_path,
        );
        let store = MemoryStore::default();
        set_tv_session(&store, COOKIE).unwrap();
        let e = build(
            &SessionEnvInput {
                vault: Path::new("/v"),
                claude: Path::new("/bin/claude"),
                settings: &settings,
                runtime: &rt,
                secrets: &store,
                platform: p,
                base_path: Some(("PATH".into(), "/usr/bin".into())),
            },
            "test",
        );
        assert!(e.has_tv_session);
        assert_eq!(e.env["TV_SESSIONID"], COOKIE);
        assert_eq!(e.env["MACRO_PYTHON"], py.to_string_lossy());
        assert_eq!(e.env["MACRO_CLAUDE"], "/bin/claude");
        assert_eq!(e.env["MACRO_VAULT"], "/v");
        assert_eq!(e.env["TV_CDP_URL"], "http://127.0.0.1:9333");
        assert_eq!(e.env["PYTHONIOENCODING"], "utf-8");
        assert_eq!(e.env["DISABLE_AUTOUPDATER"], "1");
        let scripts = py.parent().unwrap().to_string_lossy().into_owned();
        assert_eq!(e.env["PATH"], format!("{scripts}{}/usr/bin", p.list_sep()));
        assert!(!format!("{e:?}").contains(COOKIE), "Debug shows keys only");
    }

    #[test]
    fn without_a_cookie_or_a_python_the_session_still_gets_the_rest() {
        use tracing_subscriber::layer::SubscriberExt;
        let settings = Settings::default();
        let rt = crate::runtime::resolve(Path::new("/nonexistent-data/py"), None, "");
        let data = tempfile::tempdir().unwrap();
        let j = crate::journal::build(
            crate::journal::SessionKind::App,
            data.path(),
            crate::journal::JournalLevel::Normal,
        );
        let sub = tracing_subscriber::registry().with(j.layer);
        let e = tracing::subscriber::with_default(sub, || {
            build(
                &SessionEnvInput {
                    vault: Path::new("/v"),
                    claude: Path::new("/bin/claude"),
                    settings: &settings,
                    runtime: &rt,
                    secrets: &MemoryStore::default(),
                    platform: Platform::Posix,
                    base_path: Some(("PATH".into(), "/usr/bin".into())),
                },
                "chat x",
            )
        });
        assert!(j.guard.flush());
        let text = std::fs::read_to_string(j.guard.file()).unwrap();
        let warn = text
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|l| {
                l["msg"]
                    .as_str()
                    .is_some_and(|m| m.contains("no TradingView sessionid"))
            })
            .expect("the missing cookie is in the journal");
        assert_eq!(warn["lvl"], "WARN");
        assert_eq!(warn["who"], "chat x");
        assert!(!e.has_tv_session && e.python.is_none());
        assert!(!e.env.contains_key("TV_SESSIONID"));
        assert!(!e.env.contains_key("MACRO_PYTHON"));
        assert_eq!(e.env["PATH"], "/usr/bin", "PATH untouched without a venv");
        for k in [
            "MACRO_VAULT",
            "MACRO_CLAUDE",
            "TV_CDP_URL",
            "PYTHONIOENCODING",
        ] {
            assert!(e.env.contains_key(k), "{k}");
        }
    }
}
