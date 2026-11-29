//! In-app updates from GitHub Releases (TZ item 22, stage 7) — port of
//! `src/main/updater.ts` without electron-updater.
//!
//! Rules kept from the old app:
//! * only the CHECK is automatic (once a day, switchable: `update_check`);
//!   the download and the install are each a press;
//! * never install over a chat turn, a task or a scheduled review: the
//!   installer replaces `strategy-desk.exe`, which the Task Scheduler's
//!   `strategy-desk run` is executing at 09:30 / 16:00 / 20:00;
//! * the installer is verified against the release's `.sha256` before it may
//!   be started; the file under its real name is always a verified one.
//!
//! Install = start the installer with `/S /RELAUNCH` (detached) and end this
//! process; the installer waits until the exe is free, replaces it and
//! starts the desk again. The UI does nothing for it.
//!
//! The pure decisions live in [`logic`]; the network is a [`crate::fetch::Http`]
//! and the process side a [`Launcher`], both replaceable in tests.

pub mod logic;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::fetch::{self, FetchError, Http};
use logic::{Busy, Found, Version};

/// Why «Установить» waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateBlock {
    ChatRunning,
    TaskRunning,
    ReviewRunning,
}

/// CONTRACTS.md «Обновления (этап 7)».
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        /// The release's text (Markdown), at most `logic::NOTES_MAX_CHARS`.
        notes: String,
    },
    Downloading {
        version: String,
        done: u64,
        /// 0 = the size is not known.
        total: u64,
    },
    /// Downloaded and verified; «Установить» may be pressed.
    Ready {
        version: String,
    },
    /// «Установить» was pressed while something ran. Pressing again asks again.
    Blocked {
        version: String,
        reason: UpdateBlock,
    },
    Failed {
        /// `update.error.*` or `fetch.error.*`.
        error_key: String,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateView {
    pub state: UpdateState,
    /// The running version (`0.3.0`, or `0.3.0-dev` for a build without a release version).
    pub current: String,
    /// The last check, ms since epoch; 0 = never.
    pub checked_at: i64,
}

/// i18n keys of the updater (besides `fetch.error.*`).
pub mod keys {
    pub const BAD_ANSWER: &str = "update.error.bad_answer";
    pub const NO_CHECKSUM: &str = "update.error.no_checksum";
    pub const NOT_INSTALLED: &str = "update.error.not_installed";
    pub const LAUNCH: &str = "update.error.launch";
    pub const NOTHING_TO_INSTALL: &str = "update.error.nothing_to_install";
}

/// The test seam for the env override of the running version.
pub const PRETEND_ENV: &str = "DESK_UPDATE_PRETEND";

/// The version this binary reports: `DESK_VERSION` set at build time by the
/// release script (the installer carries the same), else the workspace
/// version. `DESK_UPDATE_PRETEND` at run time makes it look older, so the
/// whole path can be tried against a real release.
pub fn current_version() -> String {
    std::env::var(PRETEND_ENV)
        .ok()
        .filter(|v| Version::parse(v).is_some())
        .unwrap_or_else(|| {
            option_env!("DESK_VERSION")
                .filter(|v| Version::parse(v).is_some())
                .unwrap_or(env!("CARGO_PKG_VERSION"))
                .to_string()
        })
}

/// An installed desk has the uninstaller beside it (the NSIS layout). A dev
/// run never checks by itself and refuses to install.
pub fn installed(exe_dir: Option<&Path>) -> bool {
    exe_dir.is_some_and(|d| d.join("uninstall.exe").is_file())
}

/// Starting the installer and leaving.
pub trait Launcher: Send + Sync {
    /// Start `installer args…` detached from this process.
    fn launch(&self, installer: &Path, args: &[&str]) -> std::io::Result<()>;
    /// End this process, so the installer can replace the exe.
    fn exit(&self);
}

/// The real one.
pub struct ProcessLauncher;

impl Launcher for ProcessLauncher {
    fn launch(&self, installer: &Path, args: &[&str]) -> std::io::Result<()> {
        let mut cmd = std::process::Command::new(installer);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: it outlives us.
            cmd.creation_flags(0x0000_0008 | 0x0000_0200);
        }
        cmd.spawn().map(drop)
    }

    fn exit(&self) {
        // Nothing is running (checked by `may_install`), and every file the
        // desk writes is written atomically, so ending here loses nothing.
        // The window is closed with the process.
        std::process::exit(0);
    }
}

/// What a background step reports back to the app's loop.
#[derive(Debug)]
pub enum UpdateEvent {
    Checked {
        at: i64,
        result: Result<Option<Found>, FetchError>,
    },
    Progress {
        done: u64,
        total: u64,
    },
    Downloaded(Result<PathBuf, FetchError>),
}

/// The updater as the app's loop owns it.
pub struct Updater {
    pub view: UpdateView,
    current: Version,
    found: Option<Found>,
    ready: Option<PathBuf>,
    dir: PathBuf,
    state_file: PathBuf,
    pub http: Arc<dyn Http>,
    pub launcher: Arc<dyn Launcher>,
    pub installed: bool,
}

/// The four ways a press can go that need the loop's help.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do (a press in a state that does not take it).
    None,
    /// Run `check` on the blocking pool.
    Check,
    /// Run `download` on the blocking pool.
    Download(Found),
    /// The installer is running: end the process.
    Exit,
}

impl Updater {
    /// `data` = the desk's data folder: `update.json` (the last check) and
    /// `updates/` (the downloaded installer) live there.
    pub fn new(
        data: &Path,
        current: String,
        http: Arc<dyn Http>,
        launcher: Arc<dyn Launcher>,
        installed: bool,
    ) -> Self {
        let state_file = data.join("update.json");
        let checked_at = std::fs::read(&state_file)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("checked_at").and_then(serde_json::Value::as_i64))
            .unwrap_or(0);
        let parsed = Version::parse(&current).unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
            pre: Vec::new(),
        });
        Self {
            view: UpdateView {
                state: UpdateState::Idle,
                current,
                checked_at,
            },
            current: parsed,
            found: None,
            ready: None,
            dir: data.join("updates"),
            state_file,
            http,
            launcher,
            installed,
        }
    }

    fn version(&self) -> String {
        self.found
            .as_ref()
            .map(|f| f.version.to_string())
            .unwrap_or_default()
    }

    /// When the automatic check is due (none while a check, a download or a
    /// downloaded installer is in the air).
    pub fn next_check(&self, enabled: bool, started_at: i64) -> Option<i64> {
        match self.view.state {
            UpdateState::Checking
            | UpdateState::Downloading { .. }
            | UpdateState::Ready { .. }
            | UpdateState::Blocked { .. } => None,
            _ => logic::next_check_at(enabled, self.installed, self.view.checked_at, started_at),
        }
    }

    /// `CheckUpdate`.
    pub fn press_check(&mut self) -> Step {
        if matches!(
            self.view.state,
            UpdateState::Checking | UpdateState::Downloading { .. }
        ) {
            return Step::None;
        }
        self.view.state = UpdateState::Checking;
        Step::Check
    }

    /// `DownloadUpdate`: from «Available» (or a failed download of it).
    pub fn press_download(&mut self) -> Step {
        let Some(found) = self.found.clone() else {
            return Step::None;
        };
        if !matches!(
            self.view.state,
            UpdateState::Available { .. } | UpdateState::Failed { .. }
        ) {
            return Step::None;
        }
        self.view.state = UpdateState::Downloading {
            version: found.version.to_string(),
            done: 0,
            total: found.installer.size,
        };
        Step::Download(found)
    }

    /// `InstallUpdate`: from «Ready» or «Blocked», when nothing runs.
    pub fn press_install(&mut self, busy: Busy) -> Step {
        if !matches!(
            self.view.state,
            UpdateState::Ready { .. } | UpdateState::Blocked { .. }
        ) {
            return Step::None;
        }
        let version = self.version();
        let Some(path) = self.ready.clone().filter(|p| p.is_file()) else {
            self.ready = None;
            self.fail(keys::NOTHING_TO_INSTALL, "");
            return Step::None;
        };
        if let Err(reason) = logic::may_install(busy) {
            self.view.state = UpdateState::Blocked { version, reason };
            return Step::None;
        }
        if !self.installed {
            self.fail(keys::NOT_INSTALLED, "");
            return Step::None;
        }
        match self.launcher.launch(&path, &logic::INSTALLER_ARGS) {
            Ok(()) => Step::Exit,
            Err(e) => {
                self.fail(keys::LAUNCH, &e.to_string());
                Step::None
            }
        }
    }

    fn fail(&mut self, key: &str, detail: &str) {
        self.view.state = UpdateState::Failed {
            error_key: key.into(),
            detail: detail.chars().take(400).collect(),
        };
    }

    /// Fold a background step's report.
    pub fn on_event(&mut self, ev: UpdateEvent) {
        match ev {
            UpdateEvent::Checked { at, result } => {
                self.view.checked_at = at;
                let body = serde_json::json!({ "checked_at": at }).to_string();
                if let Some(dir) = self.state_file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                    let _ = crate::vault_write::atomic_write(dir, "update.json", body.as_bytes());
                }
                match result {
                    Ok(None) => {
                        self.found = None;
                        self.view.state = UpdateState::UpToDate;
                    }
                    Ok(Some(f)) => {
                        let version = f.version.to_string();
                        let same = self.found.as_ref().is_some_and(|o| o.version == f.version);
                        if same && self.ready.as_ref().is_some_and(|p| p.is_file()) {
                            // Already downloaded: the check does not undo that.
                            self.view.state = UpdateState::Ready { version };
                        } else {
                            self.ready = None;
                            self.view.state = UpdateState::Available {
                                version,
                                notes: f.notes.clone(),
                            };
                        }
                        self.found = Some(f);
                    }
                    Err(e) => self.fail(e.key(), &e.to_string()),
                }
            }
            UpdateEvent::Progress { done, total } => {
                if let UpdateState::Downloading {
                    done: d, total: t, ..
                } = &mut self.view.state
                {
                    *d = done;
                    if total > 0 {
                        *t = total;
                    }
                }
            }
            UpdateEvent::Downloaded(Ok(path)) => {
                self.ready = Some(path);
                self.view.state = UpdateState::Ready {
                    version: self.version(),
                };
            }
            UpdateEvent::Downloaded(Err(e)) => self.fail(e.key(), &e.to_string()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn current(&self) -> &Version {
        &self.current
    }
}

/// Ask GitHub (blocking).
pub fn check(http: &dyn Http, current: &Version) -> Result<Option<Found>, FetchError> {
    let body = http.get(
        &logic::releases_url(),
        "application/vnd.github+json",
        4 * 1024 * 1024,
    )?;
    let releases =
        logic::parse_releases(&body).ok_or_else(|| FetchError::Archive(keys::BAD_ANSWER.into()))?;
    Ok(logic::pick(&releases, current))
}

/// Fetch the checksum, then the installer into `dir`, verified (blocking).
/// Older installers in `dir` are removed first: one download is kept.
pub fn download(
    http: &dyn Http,
    found: &Found,
    dir: &Path,
    progress: fetch::Progress<'_>,
) -> Result<PathBuf, FetchError> {
    let sums = http.get(
        &found.sha256.browser_download_url,
        "application/octet-stream",
        4096,
    )?;
    let want = logic::parse_sha256_file(&String::from_utf8_lossy(&sums), &found.installer.name)
        .ok_or_else(|| FetchError::Archive(keys::NO_CHECKSUM.into()))?;
    std::fs::create_dir_all(dir)?;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.filter_map(Result::ok) {
            if e.file_name() != std::ffi::OsStr::new(&found.installer.name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let dest = dir.join(&found.installer.name);
    // A complete, verified copy from an earlier run is not fetched again.
    if fetch::sha256_file(&dest).ok() == Some(want) {
        let n = std::fs::metadata(&dest).map_or(0, |m| m.len());
        progress(n, Some(n));
        return Ok(dest);
    }
    fetch::download_verified(
        http,
        &found.installer.browser_download_url,
        &dest,
        &want,
        progress,
    )?;
    Ok(dest)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fetch::FakeHttp;
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct FakeLauncher {
        pub launched: Mutex<Vec<(PathBuf, Vec<String>)>>,
        pub fail: bool,
    }

    impl Launcher for FakeLauncher {
        fn launch(&self, installer: &Path, args: &[&str]) -> std::io::Result<()> {
            if self.fail {
                return Err(std::io::Error::other("refused"));
            }
            self.launched.lock().unwrap().push((
                installer.to_path_buf(),
                args.iter().map(|a| a.to_string()).collect(),
            ));
            Ok(())
        }
        fn exit(&self) {}
    }

    pub(crate) const INSTALLER: &[u8] = b"MZ pretend installer bytes";

    /// A GitHub with one release `v<version>` carrying our two assets.
    pub(crate) fn github(http: &FakeHttp, version: &str, sha_text: Option<String>) {
        let inst = logic::installer_name(version);
        let sha = logic::sha256_name(version);
        let base =
            format!("https://github.com/Miha21222/strategy-desk/releases/download/v{version}");
        let json = serde_json::json!([{
            "tag_name": format!("v{version}"),
            "body": "Что нового",
            "assets": [
                {"name": inst, "browser_download_url": format!("{base}/{inst}"), "size": INSTALLER.len()},
                {"name": sha, "browser_download_url": format!("{base}/{sha}"), "size": 100},
            ]
        }]);
        http.route(&logic::releases_url(), Ok(json.to_string().into_bytes()));
        http.route(&format!("{base}/{inst}"), Ok(INSTALLER.to_vec()));
        let sum = sha_text
            .unwrap_or_else(|| format!("{}  {inst}", fetch::hex(&fetch::sha256(INSTALLER))));
        http.route(&format!("{base}/{sha}"), Ok(sum.into_bytes()));
    }

    fn updater(data: &Path, http: Arc<FakeHttp>, l: Arc<FakeLauncher>) -> Updater {
        Updater::new(data, "0.3.0".into(), http, l, true)
    }

    fn run_check(u: &mut Updater, at: i64) {
        assert_eq!(u.press_check(), Step::Check);
        let r = check(u.http.as_ref(), u.current());
        u.on_event(UpdateEvent::Checked { at, result: r });
    }

    fn run_download(u: &mut Updater) {
        let Step::Download(f) = u.press_download() else {
            panic!("no download step: {:?}", u.view.state)
        };
        let mut seen = Vec::new();
        let r = download(u.http.as_ref(), &f, u.dir(), &mut |d, t| seen.push((d, t)));
        for (done, total) in seen {
            u.on_event(UpdateEvent::Progress {
                done,
                total: total.unwrap_or(0),
            });
        }
        u.on_event(UpdateEvent::Downloaded(r));
    }

    #[test]
    fn check_download_install_the_happy_path() {
        let d = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::default());
        github(&http, "0.3.1", None);
        let l = Arc::new(FakeLauncher::default());
        let mut u = updater(d.path(), Arc::clone(&http), Arc::clone(&l));
        assert_eq!(u.view.checked_at, 0);
        run_check(&mut u, 42);
        assert_eq!(
            u.view.state,
            UpdateState::Available {
                version: "0.3.1".into(),
                notes: "Что нового".into()
            }
        );
        assert_eq!(u.view.checked_at, 42);
        // The check time survives a restart.
        let again = updater(d.path(), Arc::clone(&http), Arc::clone(&l));
        assert_eq!(again.view.checked_at, 42);

        // Install before a download does nothing.
        assert_eq!(u.press_install(Busy::default()), Step::None);
        run_download(&mut u);
        assert_eq!(
            u.view.state,
            UpdateState::Ready {
                version: "0.3.1".into()
            }
        );
        let file = d
            .path()
            .join("updates")
            .join("strategy-desk-0.3.1-x64-setup.exe");
        assert_eq!(std::fs::read(&file).unwrap(), INSTALLER);

        // Busy: blocked with the reason, nothing launched; pressing again
        // once it is quiet installs.
        let busy = Busy {
            review: true,
            ..Busy::default()
        };
        assert_eq!(u.press_install(busy), Step::None);
        assert_eq!(
            u.view.state,
            UpdateState::Blocked {
                version: "0.3.1".into(),
                reason: UpdateBlock::ReviewRunning
            }
        );
        assert!(l.launched.lock().unwrap().is_empty());
        assert_eq!(u.press_install(Busy::default()), Step::Exit);
        assert_eq!(
            *l.launched.lock().unwrap(),
            [(file, vec!["/S".to_string(), "/RELAUNCH".to_string()])]
        );
    }

    #[test]
    fn a_wrong_checksum_never_reaches_ready() {
        let d = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::default());
        let inst = logic::installer_name("0.3.1");
        github(&http, "0.3.1", Some(format!("{}  {inst}", "0".repeat(64))));
        let l = Arc::new(FakeLauncher::default());
        let mut u = updater(d.path(), Arc::clone(&http), Arc::clone(&l));
        run_check(&mut u, 1);
        run_download(&mut u);
        assert!(
            matches!(&u.view.state, UpdateState::Failed { error_key, .. } if error_key == "fetch.error.hash"),
            "{:?}",
            u.view.state
        );
        assert_eq!(
            std::fs::read_dir(d.path().join("updates")).unwrap().count(),
            0
        );
        assert_eq!(u.press_install(Busy::default()), Step::None);
        // A checksum file for another name is no checksum.
        github(
            &http,
            "0.3.1",
            Some(format!("{}  other.exe", "0".repeat(64))),
        );
        assert!(matches!(u.press_download(), Step::Download(_)));
        let f = u.found.clone().unwrap();
        let e = download(http.as_ref(), &f, u.dir(), &mut |_, _| {}).unwrap_err();
        assert_eq!(e, FetchError::Archive(keys::NO_CHECKSUM.into()));
    }

    #[test]
    fn up_to_date_offline_and_a_dev_run() {
        let d = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::default());
        github(&http, "0.3.0", None);
        let l = Arc::new(FakeLauncher::default());
        let mut u = updater(d.path(), Arc::clone(&http), Arc::clone(&l));
        run_check(&mut u, 5);
        assert_eq!(u.view.state, UpdateState::UpToDate);
        assert_eq!(u.press_download(), Step::None);

        let offline = Arc::new(FakeHttp::default());
        offline.route(
            &logic::releases_url(),
            Err(FetchError::Network("dns".into())),
        );
        let mut u = updater(d.path(), offline, Arc::clone(&l));
        run_check(&mut u, 6);
        assert!(
            matches!(&u.view.state, UpdateState::Failed { error_key, .. } if error_key == "fetch.error.network")
        );
        assert_eq!(
            u.view.checked_at, 6,
            "a failed check counts: no retry storm"
        );

        // A dev build (no uninstaller beside it) checks on demand but never installs.
        github(&http, "0.3.1", None);
        let mut dev = Updater::new(
            d.path(),
            "0.3.0-dev".into(),
            Arc::clone(&http) as Arc<dyn Http>,
            Arc::clone(&l) as Arc<dyn Launcher>,
            false,
        );
        assert_eq!(dev.next_check(true, 0), None);
        run_check(&mut dev, 7);
        run_download(&mut dev);
        assert_eq!(dev.press_install(Busy::default()), Step::None);
        assert!(
            matches!(&dev.view.state, UpdateState::Failed { error_key, .. } if error_key == keys::NOT_INSTALLED)
        );
        assert!(l.launched.lock().unwrap().is_empty());
    }

    #[test]
    fn presses_out_of_turn_are_ignored_and_a_recheck_keeps_ready() {
        let d = tempfile::tempdir().unwrap();
        let http = Arc::new(FakeHttp::default());
        github(&http, "0.3.1", None);
        let l = Arc::new(FakeLauncher {
            fail: true,
            ..FakeLauncher::default()
        });
        let mut u = updater(d.path(), Arc::clone(&http), Arc::clone(&l));
        assert_eq!(u.press_download(), Step::None, "nothing found yet");
        assert_eq!(u.press_check(), Step::Check);
        assert_eq!(u.press_check(), Step::None, "one check at a time");
        assert_eq!(u.next_check(true, 0), None);
        let r = check(http.as_ref(), u.current());
        u.on_event(UpdateEvent::Checked { at: 1, result: r });
        run_download(&mut u);
        run_check(&mut u, 2);
        assert_eq!(
            u.view.state,
            UpdateState::Ready {
                version: "0.3.1".into()
            }
        );
        assert_eq!(
            u.next_check(true, 0),
            None,
            "no automatic check over a download"
        );
        // The launch fails: an error to show, the process stays.
        assert_eq!(u.press_install(Busy::default()), Step::None);
        assert!(
            matches!(&u.view.state, UpdateState::Failed { error_key, .. } if error_key == keys::LAUNCH)
        );
        // The downloaded file vanished: nothing to install.
        u.view.state = UpdateState::Ready {
            version: "0.3.1".into(),
        };
        std::fs::remove_dir_all(d.path().join("updates")).unwrap();
        assert_eq!(u.press_install(Busy::default()), Step::None);
        assert!(
            matches!(&u.view.state, UpdateState::Failed { error_key, .. } if error_key == keys::NOTHING_TO_INSTALL)
        );
    }

    #[test]
    fn the_version_comes_from_the_build_unless_pretended() {
        assert!(Version::parse(&current_version()).is_some());
        assert!(!installed(None));
        let d = tempfile::tempdir().unwrap();
        assert!(!installed(Some(d.path())));
        std::fs::write(d.path().join("uninstall.exe"), b"").unwrap();
        assert!(installed(Some(d.path())));
    }
}
