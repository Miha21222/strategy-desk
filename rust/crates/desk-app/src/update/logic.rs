//! The updater's pure half (no I/O, no clock): version order, which release
//! and which asset, the `.sha256` file, «may it install now», when to check.
//! Everything that decides is here and tested; `update::Updater` only moves
//! bytes and states.

use std::cmp::Ordering;

use serde::Deserialize;

use super::UpdateBlock;

/// The release page this desk updates from (public: no token).
pub const OWNER: &str = "Miha21222";
pub const REPO: &str = "strategy-desk";

/// GitHub's REST list of releases, newest first. The Electron desk publishes
/// into the same repository (`Strategy-Desk-<v>-x64.exe`), so the list is
/// read and filtered by asset name rather than trusting `/releases/latest`.
pub fn releases_url() -> String {
    format!("https://api.github.com/repos/{OWNER}/{REPO}/releases?per_page=20")
}

/// The installer asset of a version. Deliberately unlike the Electron asset
/// (`Strategy-Desk-<v>-x64.exe`): this desk never runs the old app's installer.
pub fn installer_name(version: &str) -> String {
    format!("strategy-desk-{version}-x64-setup.exe")
}

/// Its checksum: one line `<sha256 hex>  <installer name>` (sha256sum format,
/// the same the Electron releases carry).
pub fn sha256_name(version: &str) -> String {
    format!("{}.sha256", installer_name(version))
}

/// Release notes shown in the UI are cut to this many characters.
pub const NOTES_MAX_CHARS: usize = 4000;

/// A semantic version (`major.minor.patch[-pre][+build]`), compared by the
/// semver 2.0 precedence rules; the build part is ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreId {
    Num(u64),
    Text(String),
}

impl Version {
    /// `0.3.0`, `v0.3.0`, `0.3.0-dev`, `1.2.3-rc.1+build.5`. Leading zeros in a
    /// number and empty parts are refused, as semver says.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let s = s.strip_prefix('v').unwrap_or(s);
        let s = s.split_once('+').map_or(s, |(v, _)| v);
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        let num = |p: &str| -> Option<u64> {
            (!p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0')))
            .then(|| p.parse().ok())
            .flatten()
        };
        let mut it = core.split('.');
        let (major, minor, patch) = (num(it.next()?)?, num(it.next()?)?, num(it.next()?)?);
        if it.next().is_some() {
            return None;
        }
        let pre = match pre {
            None => Vec::new(),
            Some(p) => p
                .split('.')
                .map(|id| {
                    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        None
                    } else if id.bytes().all(|b| b.is_ascii_digit()) {
                        num(id).map(PreId::Num)
                    } else {
                        Some(PreId::Text(id.to_string()))
                    }
                })
                .collect::<Option<Vec<_>>>()?,
        };
        Some(Version {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_pre(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (i, p) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match p {
                PreId::Num(n) => write!(f, "{n}")?,
                PreId::Text(t) => f.write_str(t)?,
            }
        }
        Ok(())
    }
}

impl Ord for PreId {
    fn cmp(&self, o: &Self) -> Ordering {
        match (self, o) {
            (PreId::Num(a), PreId::Num(b)) => a.cmp(b),
            (PreId::Num(_), PreId::Text(_)) => Ordering::Less,
            (PreId::Text(_), PreId::Num(_)) => Ordering::Greater,
            (PreId::Text(a), PreId::Text(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(o.major, o.minor, o.patch))
            .then_with(|| match (self.pre.is_empty(), o.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A pre-release comes before its release.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&o.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// What the desk reads of a GitHub release (the rest of the JSON is ignored).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

/// `None` = the answer was not a release list at all.
pub fn parse_releases(json: &[u8]) -> Option<Vec<GhRelease>> {
    // Lenient per release: one odd entry does not hide the others.
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    Some(
        v.as_array()?
            .iter()
            .filter_map(|r| serde_json::from_value(r.clone()).ok())
            .collect(),
    )
}

/// A release worth offering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub version: Version,
    pub notes: String,
    pub installer: GhAsset,
    pub sha256: GhAsset,
}

/// The newest published (not draft, not pre-release) release newer than
/// `current` that carries THIS desk's installer and its checksum, both over
/// https. `None` = up to date.
pub fn pick(releases: &[GhRelease], current: &Version) -> Option<Found> {
    releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let v = Version::parse(&r.tag_name)?;
            if v.is_pre() || v <= *current {
                return None;
            }
            let asset = |name: &str| {
                r.assets
                    .iter()
                    .find(|a| a.name == name && a.browser_download_url.starts_with("https://"))
                    .cloned()
            };
            let shown = v.to_string();
            Some(Found {
                installer: asset(&installer_name(&shown))?,
                sha256: asset(&sha256_name(&shown))?,
                notes: r
                    .body
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(NOTES_MAX_CHARS)
                    .collect(),
                version: v,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// The checksum in a `.sha256` file for `file_name`: the first line that
/// holds 64 hex digits. A name after the hash, if present, must be this file
/// (`*name` = sha256sum's binary mode). A BOM and CRLF are fine (PowerShell).
pub fn parse_sha256_file(text: &str, file_name: &str) -> Option<[u8; 32]> {
    text.trim_start_matches('\u{feff}').lines().find_map(|l| {
        let mut parts = l.split_whitespace();
        let sum = crate::fetch::parse_hex(parts.next()?)?;
        match parts.next() {
            None => Some(sum),
            Some(n) if n.trim_start_matches('*') == file_name => Some(sum),
            Some(_) => None,
        }
    })
}

/// What is running now, as far as the install is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Busy {
    /// A chat turn streams (the macro chat's own review included).
    pub chat: bool,
    /// A task runs (uv sync, the Claude login, …).
    pub task: bool,
    /// A scheduled `strategy-desk run` holds its lock: the Task Scheduler's
    /// review, which the desk did not start and must not cut off.
    pub review: bool,
}

/// The installer replaces the exe and exits this process: never over a
/// turn, a task or a scheduled review (TZ item 22).
pub fn may_install(b: Busy) -> Result<(), UpdateBlock> {
    if b.chat {
        Err(UpdateBlock::ChatRunning)
    } else if b.task {
        Err(UpdateBlock::TaskRunning)
    } else if b.review {
        Err(UpdateBlock::ReviewRunning)
    } else {
        Ok(())
    }
}

pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// The first automatic check waits this long after start: the start-up
/// belongs to the day's data, not to GitHub.
pub const FIRST_CHECK_DELAY_MS: i64 = 60 * 1000;

/// When the next automatic check is due (ms since epoch), or `None` when
/// there is none: switched off, or not an installed desk (a dev run never
/// asks GitHub by itself). Once a day, counted from the last check of any
/// kind, persisted, so restarting the desk does not ask again.
pub fn next_check_at(
    enabled: bool,
    installed: bool,
    checked_at: i64,
    started_at: i64,
) -> Option<i64> {
    (enabled && installed).then(|| (checked_at + DAY_MS).max(started_at + FIRST_CHECK_DELAY_MS))
}

/// The arguments the downloaded installer is started with: silent, then it
/// starts the desk again itself (`rust/packaging/installer.nsi`).
pub const INSTALLER_ARGS: [&str; 2] = ["/S", "/RELAUNCH"];

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    #[test]
    fn versions_parse_and_print() {
        assert_eq!(v("0.3.0").to_string(), "0.3.0");
        assert_eq!(v("v1.2.3").to_string(), "1.2.3");
        assert_eq!(v("1.2.3-rc.1+build.7").to_string(), "1.2.3-rc.1");
        assert_eq!(v("0.3.0-dev").pre, [PreId::Text("dev".into())]);
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3-01",
            "a.b.c",
            "1.2.3-ä",
            " v",
            "-1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn semver_precedence() {
        // The semver 2.0 spec's own chain.
        let chain = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for w in chain.windows(2) {
            assert!(v(w[0]) < v(w[1]), "{} < {}", w[0], w[1]);
        }
        assert!(v("0.10.0") > v("0.9.9"), "numeric, not lexical");
        assert!(v("0.3.0-dev") < v("0.3.0"), "a dev build takes the release");
        assert_eq!(v("1.0.0+a").cmp(&v("1.0.0+b")), Ordering::Equal);
    }

    fn rel(tag: &str, names: &[&str]) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            body: Some(format!("  notes of {tag}  ")),
            assets: names
                .iter()
                .map(|n| GhAsset {
                    name: (*n).into(),
                    browser_download_url: format!("https://github.com/dl/{n}"),
                    size: 1,
                })
                .collect(),
        }
    }

    fn full(tag: &str) -> GhRelease {
        let ver = tag.trim_start_matches('v');
        rel(tag, &[&installer_name(ver), &sha256_name(ver)])
    }

    #[test]
    fn picks_the_newest_release_with_this_desks_assets() {
        let list = vec![
            // The Electron desk's own release: never ours.
            rel(
                "v0.2.9",
                &[
                    "Strategy-Desk-0.2.9-x64.exe",
                    "Strategy-Desk-0.2.9-x64.exe.sha256",
                    "latest.yml",
                ],
            ),
            full("v0.3.1"),
            full("v0.3.2"),
            // No checksum: not offered.
            rel("v0.4.0", &[&installer_name("0.4.0")]),
            GhRelease {
                draft: true,
                ..full("v0.5.0")
            },
            GhRelease {
                prerelease: true,
                ..full("v0.6.0")
            },
            full("v0.7.0-rc.1"),
        ];
        let f = pick(&list, &v("0.3.0")).unwrap();
        assert_eq!(f.version, v("0.3.2"));
        assert_eq!(f.notes, "notes of v0.3.2");
        assert_eq!(f.installer.name, "strategy-desk-0.3.2-x64-setup.exe");
        assert_eq!(f.sha256.name, "strategy-desk-0.3.2-x64-setup.exe.sha256");
        assert_eq!(pick(&list, &v("0.3.2")), None, "equal is up to date");
        assert_eq!(pick(&list, &v("1.0.0")), None, "never a downgrade");
        assert_eq!(pick(&list, &v("0.3.2-dev")).unwrap().version, v("0.3.2"));
        assert_eq!(pick(&[], &v("0.3.0")), None);

        // An http (not https) asset is not followed.
        let mut plain = full("v0.9.0");
        plain.assets[0].browser_download_url = "http://evil/x.exe".into();
        assert_eq!(pick(&[plain], &v("0.3.0")), None);
    }

    #[test]
    fn notes_are_capped() {
        let mut r = full("v1.0.0");
        r.body = Some("ж".repeat(NOTES_MAX_CHARS + 10));
        assert_eq!(
            pick(&[r], &v("0.1.0")).unwrap().notes.chars().count(),
            NOTES_MAX_CHARS
        );
    }

    #[test]
    fn releases_json_is_read_leniently() {
        let json = br#"[{"tag_name":"v0.3.1","assets":[{"name":"a","browser_download_url":"https://x"}],"extra":1},
                        {"no_tag": true},
                        {"tag_name":"v0.3.2","draft":false,"prerelease":false,"body":null,"assets":[]}]"#;
        let r = parse_releases(json).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].assets[0].size, 0);
        assert_eq!(r[1].body, None);
        assert_eq!(
            parse_releases(br#"{"message":"API rate limit exceeded"}"#),
            None
        );
        assert_eq!(parse_releases(b"<html>"), None);
    }

    #[test]
    fn sha256_files() {
        let name = "strategy-desk-0.3.1-x64-setup.exe";
        let h = "341b4d9dc744157aebc8995ea52056355f8dfcad41aea02da3507a3b23325f12";
        let want = crate::fetch::parse_hex(h);
        // The Electron release's own format, without a final newline.
        assert_eq!(parse_sha256_file(&format!("{h}  {name}"), name), want);
        assert_eq!(parse_sha256_file(&format!("{h} *{name}\n"), name), want);
        assert_eq!(
            parse_sha256_file(&format!("\u{feff}{}\r\n", h.to_uppercase()), name),
            want
        );
        assert_eq!(parse_sha256_file(&format!("{h}  other.exe\n"), name), None);
        assert_eq!(
            parse_sha256_file(&format!("# comment\n{h}  other.exe\n{h}  {name}\n"), name),
            want
        );
        assert_eq!(parse_sha256_file("", name), None);
        assert_eq!(parse_sha256_file("Not Found", name), None);
    }

    #[test]
    fn install_waits_for_a_chat_a_task_and_a_review() {
        assert_eq!(may_install(Busy::default()), Ok(()));
        let all = Busy {
            chat: true,
            task: true,
            review: true,
        };
        assert_eq!(may_install(all), Err(UpdateBlock::ChatRunning));
        assert_eq!(
            may_install(Busy { chat: false, ..all }),
            Err(UpdateBlock::TaskRunning)
        );
        assert_eq!(
            may_install(Busy {
                review: true,
                ..Busy::default()
            }),
            Err(UpdateBlock::ReviewRunning)
        );
    }

    #[test]
    fn checks_once_a_day_and_never_by_themselves_in_a_dev_run() {
        let start = 1_000 * DAY_MS;
        assert_eq!(next_check_at(false, true, 0, start), None);
        assert_eq!(next_check_at(true, false, 0, start), None);
        // Never checked: a minute after start.
        assert_eq!(
            next_check_at(true, true, 0, start),
            Some(start + FIRST_CHECK_DELAY_MS)
        );
        // Checked an hour ago (an earlier run of the desk): a day after that.
        let hour = 60 * 60 * 1000;
        assert_eq!(
            next_check_at(true, true, start - hour, start),
            Some(start - hour + DAY_MS)
        );
        // Checked 30 h ago: due, but not before the start-up minute.
        assert_eq!(
            next_check_at(true, true, start - 30 * hour, start),
            Some(start + FIRST_CHECK_DELAY_MS)
        );
    }

    #[test]
    fn asset_names() {
        assert_eq!(installer_name("0.3.0"), "strategy-desk-0.3.0-x64-setup.exe");
        assert!(releases_url().starts_with("https://api.github.com/repos/Miha21222/strategy-desk/"));
        assert_eq!(INSTALLER_ARGS, ["/S", "/RELAUNCH"]);
    }
}
