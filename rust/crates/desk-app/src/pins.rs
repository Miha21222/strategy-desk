//! `rust/packaging/pins.toml`: the outside inputs of a release, pinned in one file
//! that the build script, the release workflow and this crate all read.
//! Here: the uv the provision-runtime task downloads (stage 7).

/// The file itself, compiled in.
pub const PINS_TOML: &str = include_str!("../../../packaging/pins.toml");

/// `key = "value"` of the flat file; comments and blank lines skipped.
pub fn get_in<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then_some(())?;
        v.trim().strip_prefix('"')?.strip_suffix('"')
    })
}

/// A key of the compiled-in pins.
pub fn get(key: &str) -> Option<&'static str> {
    get_in(PINS_TOML, key)
}

/// The uv build the bundled runtime is provisioned with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UvPin {
    pub version: &'static str,
    /// The PyPI wheel (a zip).
    pub url: &'static str,
    pub sha256: &'static str,
    /// The path of `uv.exe` inside the wheel.
    pub member: &'static str,
    /// The sha256 of `uv.exe` itself: an existing download is re-checked with it.
    pub exe_sha256: &'static str,
}

/// `None` only if the pins file lost a key (a test pins that it has them all).
pub fn uv() -> Option<UvPin> {
    Some(UvPin {
        version: get("uv_version")?,
        url: get("uv_url")?,
        sha256: get("uv_sha256")?,
        member: get("uv_member")?,
        exe_sha256: get("uv_exe_sha256")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_has_every_key_and_well_formed_values() {
        let uv = uv().expect("all uv_* keys");
        assert!(uv.url.starts_with("https://files.pythonhosted.org/"));
        assert!(uv.url.ends_with("-py3-none-win_amd64.whl"));
        assert!(
            uv.url.contains(uv.version),
            "the URL is of the pinned version"
        );
        assert!(uv.member.starts_with(&format!("uv-{}.data/", uv.version)));
        assert!(uv.member.ends_with("/uv.exe"));
        for h in [uv.sha256, uv.exe_sha256] {
            assert!(crate::fetch::parse_hex(h).is_some(), "{h}");
        }
        let commit = get("tvmcp_commit").unwrap();
        assert_eq!(commit.len(), 40);
        assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(get("tvmcp_repo")
            .unwrap()
            .starts_with("https://github.com/"));
    }

    #[test]
    fn the_reader_takes_only_flat_quoted_values() {
        let t = "# a = \"no\"\n a = \"1\" \nb=\"two words\"\nc = 3\nd = \"x\" # late\n";
        assert_eq!(get_in(t, "a"), Some("1"));
        assert_eq!(get_in(t, "b"), Some("two words"));
        assert_eq!(get_in(t, "c"), None);
        assert_eq!(get_in(t, "d"), None, "no trailing comments in this format");
        assert_eq!(get_in(t, "z"), None);
    }
}
