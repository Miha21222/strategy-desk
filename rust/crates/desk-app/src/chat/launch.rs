//! How a chat's `claude` process is started: which binary, which prompt
//! appendix, which environment (`macroSpec` in `src/main/agent.ts`).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use desk_core::settings::Settings;

use super::model::ChatKind;
use crate::claude::process::CLAUDE_BIN_ENV;
use crate::claude::ClaudeConfig;
use crate::macro_env::Platform;
use crate::runtime::RuntimePaths;
use crate::secrets::{MemoryStore, SecretStore};
use crate::session_env::{self, SessionEnvInput};

/// Appendix to Claude Code's preset prompt for the day's review chat.
pub const MACRO_PROMPT: &str = include_str!("../../../../../prompt/macro-review.md");
/// Appendix for «+ Новый чат» (answer from memory, never run a review).
pub const ASK_PROMPT: &str = include_str!("../../../../../prompt/ask.md");

/// Seams for tests and benches; production leaves everything empty and the
/// binary is found as CONTRACTS says. `Debug` shows env keys only.
#[derive(Clone, Default)]
pub struct ClaudeLaunch {
    /// Use this binary (before `DESK_CLAUDE_BIN` and PATH).
    pub program: Option<PathBuf>,
    /// Arguments before claude's own flags.
    pub program_args: Vec<String>,
    /// Extra environment on top of the macro env. Never logged.
    pub env: BTreeMap<String, String>,
    /// Stop → kill grace; `None` = the driver's default.
    pub stop_grace: Option<Duration>,
}

impl std::fmt::Debug for ClaudeLaunch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeLaunch")
            .field("program", &self.program)
            .field("program_args", &self.program_args)
            .field("env_keys", &self.env.keys().collect::<Vec<_>>())
            .field("stop_grace", &self.stop_grace)
            .finish()
    }
}

/// What a chat's environment is built from: the app's settings and runtime
/// (kept current by the app, see `Chats::set_env`) and the credential store,
/// read at every spawn so a cookie stored a minute ago is in the next process.
#[derive(Clone)]
pub struct ChatEnv {
    pub settings: Settings,
    pub runtime: RuntimePaths,
    pub secrets: Arc<dyn SecretStore>,
}

impl ChatEnv {
    /// Before the app handed its own over (or without a data dir): defaults,
    /// an empty store, no runtime. The chat still gets the vault contract.
    pub fn bare() -> Self {
        Self {
            settings: Settings::default(),
            runtime: crate::runtime::resolve(Path::new(""), None, ""),
            secrets: Arc::new(MemoryStore::default()),
        }
    }

    /// What decides the environment, short of the cookie's value: when it
    /// moves, idle chat processes are ended so the next turn gets the new one.
    pub fn fingerprint(&self) -> String {
        let cookie = crate::secrets::tv_session(self.secrets.as_ref()).map(|c| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            c.hash(&mut h);
            h.finish()
        });
        format!(
            "{}|{}|{}|{:?}|{:?}",
            self.settings.cdp_port,
            self.settings.tvmcp_path,
            self.settings.claude_bin,
            self.runtime,
            cookie
        )
    }
}

impl std::fmt::Debug for ChatEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatEnv")
            .field("cdp_port", &self.settings.cdp_port)
            .field("runtime", &self.runtime)
            .field("secrets", &self.secrets)
            .finish()
    }
}

pub fn prompt_for(kind: ChatKind) -> &'static str {
    match kind {
        ChatKind::Macro => MACRO_PROMPT,
        ChatKind::Ask => ASK_PROMPT,
    }
}

/// The binary: the explicit one, then `DESK_CLAUDE_BIN`, then `claude` on
/// PATH (`claude.exe` on Windows — the official installer's native binary;
/// an npm `.cmd` shim cannot be spawned without a shell and is not looked for).
pub fn resolve_claude(
    explicit: Option<&Path>,
    env_bin: Option<OsString>,
    path: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    if let Some(v) = env_bin.filter(|v| !v.is_empty()) {
        return Some(v.into());
    }
    let name = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    std::env::split_paths(&path?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// [`resolve_claude`] with this process's environment.
pub fn find_claude(launch: &ClaudeLaunch) -> Option<PathBuf> {
    resolve_claude(
        launch.program.as_deref(),
        std::env::var_os(CLAUDE_BIN_ENV),
        std::env::var_os("PATH"),
    )
}

/// The session of one chat: the macro profile with the kind's appendix,
/// cwd = vault, the vault contract in the env (`session_env::build`, the
/// same builder the headless run uses), `--resume` when known.
pub fn session_config(
    kind: ChatKind,
    vault: &Path,
    claude: &Path,
    resume: Option<&str>,
    launch: &ClaudeLaunch,
    chat_env: &ChatEnv,
    who: &str,
) -> ClaudeConfig {
    let mut env = session_env::build(
        &SessionEnvInput {
            vault,
            claude,
            settings: &chat_env.settings,
            runtime: &chat_env.runtime,
            secrets: chat_env.secrets.as_ref(),
            platform: Platform::host(),
            base_path: session_env::process_path(),
        },
        who,
    )
    .env;
    env.extend(launch.env.clone());
    let mut cfg = ClaudeConfig::macro_chat(claude, vault, prompt_for(kind), env);
    cfg.program_args = launch.program_args.clone();
    cfg.resume = resume.map(str::to_string);
    if let Some(g) = launch.stop_grace {
        cfg.stop_grace = g;
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_are_the_shipped_files() {
        assert!(MACRO_PROMPT.contains("Strategy Desk"));
        assert!(ASK_PROMPT.contains("a question to the agent"));
        assert_ne!(prompt_for(ChatKind::Macro), prompt_for(ChatKind::Ask));
    }

    #[test]
    fn binary_order_explicit_env_path() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        };
        std::fs::write(dir.path().join(name), b"").unwrap();
        let path = std::env::join_paths([PathBuf::from("/no/such/dir"), dir.path().to_path_buf()])
            .unwrap();
        assert_eq!(
            resolve_claude(None, None, Some(path.clone())),
            Some(dir.path().join(name))
        );
        assert_eq!(
            resolve_claude(None, Some("/bench/fake".into()), Some(path.clone())),
            Some(PathBuf::from("/bench/fake"))
        );
        assert_eq!(
            resolve_claude(None, Some("".into()), Some(path.clone())),
            Some(dir.path().join(name))
        );
        assert_eq!(
            resolve_claude(
                Some(Path::new("/x/c")),
                Some("/bench/fake".into()),
                Some(path)
            ),
            Some(PathBuf::from("/x/c"))
        );
        assert_eq!(resolve_claude(None, None, None), None);
        assert_eq!(
            resolve_claude(None, None, Some("/no/such/dir".into())),
            None
        );
    }

    #[test]
    fn session_config_is_the_macro_profile() {
        let mut launch = ClaudeLaunch::default();
        launch.env.insert("FAKE".into(), "1".into());
        let store = MemoryStore::default();
        crate::secrets::set_tv_session(&store, "launchc00kie00000000000000000000").unwrap();
        let chat_env = ChatEnv {
            secrets: Arc::new(store),
            ..ChatEnv::bare()
        };
        let cfg = session_config(
            ChatKind::Ask,
            Path::new("/v"),
            Path::new("/bin/claude"),
            Some("sess-9"),
            &launch,
            &chat_env,
            "test",
        );
        assert_eq!(
            cfg.env.get("TV_SESSIONID").map(String::as_str),
            Some("launchc00kie00000000000000000000")
        );
        for k in ["TV_CDP_URL", "PYTHONIOENCODING", "DISABLE_AUTOUPDATER"] {
            assert!(cfg.env.contains_key(k), "{k}");
        }
        assert!(
            !cfg.args().iter().any(|a| a.contains("launchc00kie")),
            "never on argv"
        );
        assert_eq!(cfg.cwd, PathBuf::from("/v"));
        assert_eq!(cfg.resume.as_deref(), Some("sess-9"));
        assert_eq!(cfg.append_system_prompt.as_deref(), Some(ASK_PROMPT.trim()));
        assert_eq!(cfg.env.get("MACRO_VAULT").map(String::as_str), Some("/v"));
        assert_eq!(
            cfg.env.get("MACRO_CLAUDE").map(String::as_str),
            Some("/bin/claude")
        );
        assert_eq!(cfg.env.get("FAKE").map(String::as_str), Some("1"));
        assert!(cfg.args().contains(&"--resume=sess-9".to_string()));
        assert!(cfg.allowed_tools.contains(&"Skill".to_string()));
    }
}
