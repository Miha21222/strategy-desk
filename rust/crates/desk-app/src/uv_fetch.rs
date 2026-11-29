//! The first step of `provision_runtime` in an installed desk: get the pinned
//! `uv` (stage 7). The installer does not carry it (~33 MB against a 20 MB
//! budget), so the task downloads the official wheel from PyPI, checks the
//! wheel's sha256 and then `uv.exe`'s own, and keeps it in
//! `<data>/py/uv/<version>/uv.exe`. Every step is one line of the task's
//! output, so the owner sees the download like he sees `uv sync`.
//!
//! An existing `uv.exe` there is used only if its hash is the pinned one, so
//! a half-written or tampered file is replaced, never run.

use std::path::{Path, PathBuf};

use crate::fetch::{self, FetchError, Http};
use crate::pins::UvPin;

pub fn exe_name() -> &'static str {
    if cfg!(windows) {
        "uv.exe"
    } else {
        "uv"
    }
}

/// `<py root>/uv/<version>`.
pub fn uv_dir(runtime_root: &Path, pin: &UvPin) -> PathBuf {
    runtime_root.join("uv").join(pin.version)
}

/// Make sure `<dir>/uv.exe` is the pinned build; download it if not.
pub fn ensure_uv(
    http: &dyn Http,
    pin: &UvPin,
    dir: &Path,
    line: &mut dyn FnMut(String),
) -> Result<PathBuf, FetchError> {
    let want_wheel = fetch::parse_hex(pin.sha256)
        .ok_or_else(|| FetchError::Archive("bad uv_sha256 pin".into()))?;
    let want_exe = fetch::parse_hex(pin.exe_sha256)
        .ok_or_else(|| FetchError::Archive("bad uv_exe_sha256 pin".into()))?;
    let exe = dir.join(exe_name());
    if exe.is_file() {
        if fetch::sha256_file(&exe).ok() == Some(want_exe) {
            line(format!(
                "uv {} is already here, sha256 ok: {}",
                pin.version,
                exe.display()
            ));
            return Ok(exe);
        }
        line(format!(
            "uv at {} does not match the pinned sha256: downloading it again",
            exe.display()
        ));
    }
    line(format!("download uv {} <- {}", pin.version, pin.url));
    let wheel = dir.join(format!("uv-{}.whl", pin.version));
    let mut last_tenth = None;
    let n = fetch::download_verified(http, pin.url, &wheel, &want_wheel, &mut |done, total| {
        if let Some(t) = total.filter(|t| *t > 0) {
            let tenth = done * 10 / t;
            if last_tenth != Some(tenth) {
                last_tenth = Some(tenth);
                line(format!(
                    "  {}% ({:.1} of {:.1} MB)",
                    tenth * 10,
                    done as f64 / 1e6,
                    t as f64 / 1e6
                ));
            }
        }
    })?;
    line(format!("sha256 ok ({n} bytes): {}", pin.sha256));
    let res = (|| {
        let bytes = std::fs::read(&wheel)?;
        let body = fetch::zip_member(&bytes, pin.member)?;
        let got = fetch::sha256(&body);
        if got != want_exe {
            return Err(FetchError::Hash {
                want: pin.exe_sha256.to_string(),
                got: fetch::hex(&got),
            });
        }
        crate::vault_write::atomic_write(dir, exe_name(), &body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&wheel);
    res?;
    line(format!("uv.exe sha256 ok -> {}", exe.display()));
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::tests::make_zip;
    use crate::fetch::FakeHttp;

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn pin_for(wheel: &[u8], exe: &[u8]) -> UvPin {
        UvPin {
            version: "9.9.9",
            url: "https://pypi.example/uv-9.9.9-py3-none-win_amd64.whl",
            sha256: leak(fetch::hex(&fetch::sha256(wheel))),
            member: "uv-9.9.9.data/scripts/uv.exe",
            exe_sha256: leak(fetch::hex(&fetch::sha256(exe))),
        }
    }

    #[test]
    fn downloads_checks_both_hashes_then_reuses() {
        let d = tempfile::tempdir().unwrap();
        let exe_bytes: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 256) as u8).collect();
        let wheel = make_zip(&[
            ("uv/__init__.py", b"", true),
            ("uv-9.9.9.data/scripts/uv.exe", &exe_bytes, true),
        ]);
        let pin = pin_for(&wheel, &exe_bytes);
        let http = FakeHttp::default();
        http.route(pin.url, Ok(wheel.clone()));
        let dir = uv_dir(d.path(), &pin);
        let mut lines = Vec::new();
        let exe = ensure_uv(&http, &pin, &dir, &mut |l| lines.push(l)).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), exe_bytes);
        assert!(lines[0].starts_with("download uv 9.9.9 <- https://pypi.example/"));
        assert!(lines.iter().any(|l| l.contains("100%")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("sha256 ok")));
        assert!(lines.last().unwrap().starts_with("uv.exe sha256 ok"));
        // The wheel does not stay behind.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // Second time: no request at all.
        let mut again = Vec::new();
        ensure_uv(&http, &pin, &dir, &mut |l| again.push(l)).unwrap();
        assert_eq!(http.calls().len(), 1);
        assert!(again[0].contains("already here"));

        // A tampered uv.exe is replaced.
        std::fs::write(&exe, b"evil").unwrap();
        ensure_uv(&http, &pin, &dir, &mut |_| {}).unwrap();
        assert_eq!(http.calls().len(), 2);
        assert_eq!(std::fs::read(&exe).unwrap(), exe_bytes);
    }

    #[test]
    fn a_wrong_wheel_or_member_hash_leaves_nothing_runnable() {
        let d = tempfile::tempdir().unwrap();
        let exe_bytes = b"the real uv".to_vec();
        let wheel = make_zip(&[("uv-9.9.9.data/scripts/uv.exe", &exe_bytes, false)]);
        let http = FakeHttp::default();

        // The server hands out other bytes than the pin.
        let pin = pin_for(b"another wheel", &exe_bytes);
        http.route(pin.url, Ok(wheel.clone()));
        let dir = uv_dir(d.path(), &pin);
        let e = ensure_uv(&http, &pin, &dir, &mut |_| {}).unwrap_err();
        assert_eq!(e.key(), "fetch.error.hash");
        assert!(!dir.join(exe_name()).exists());

        // The wheel matches, the member inside does not.
        let pin = pin_for(&wheel, b"some other exe");
        let e = ensure_uv(&http, &pin, &dir, &mut |_| {}).unwrap_err();
        assert_eq!(e.key(), "fetch.error.hash");
        assert!(!dir.join(exe_name()).exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no wheel left");

        // Offline.
        let pin = UvPin {
            url: "https://pypi.example/offline.whl",
            ..pin_for(&wheel, &exe_bytes)
        };
        assert_eq!(
            ensure_uv(&http, &pin, &dir, &mut |_| {}).unwrap_err(),
            FetchError::Status(404)
        );
    }

    /// The real pinned wheel, when a copy sits at DESK_TEST_UV_WHEEL (the
    /// author checked the pins this way; CI has no copy and skips).
    #[test]
    fn the_pinned_wheel_if_present() {
        let Some(p) = std::env::var_os("DESK_TEST_UV_WHEEL") else {
            return;
        };
        let pin = crate::pins::uv().unwrap();
        let bytes = std::fs::read(p).unwrap();
        assert_eq!(fetch::hex(&fetch::sha256(&bytes)), pin.sha256);
        let exe = fetch::zip_member(&bytes, pin.member).unwrap();
        assert_eq!(fetch::hex(&fetch::sha256(&exe)), pin.exe_sha256);
    }
}
