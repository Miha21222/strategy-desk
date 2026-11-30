//! The desk's only HTTP client (stage 7): the updater asks GitHub Releases and
//! downloads the installer; the provision-runtime task downloads the pinned uv.
//!
//! Everything network-shaped is behind [`Http`], so tests run on a fake and
//! nothing here is reached from the frame path (callers are on tokio's
//! blocking pool). The real client is `ureq` with the OS certificate store:
//! an antivirus that scans HTTPS puts its own root into the Windows store,
//! and a bundled root list would reject it.
//!
//! On Windows the TLS is the OS's own (schannel via native-tls), elsewhere
//! rustls; see desk-app's Cargo.toml for why.
//!
//! What a download promises: the bytes land in `<dest>.part`, are hashed on
//! the way, and the file gets its real name only when the sha256 matches. A
//! file under the final name is therefore always a verified one.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

/// What went wrong, with an i18n key for the UI (`fetch.error.*`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    #[error("network: {0}")]
    Network(String),
    #[error("HTTP {0}")]
    Status(u16),
    #[error("{0}")]
    Io(String),
    #[error("sha256 mismatch: want {want}, got {got}")]
    Hash { want: String, got: String },
    #[error("archive: {0}")]
    Archive(String),
    #[error("too large: more than {0} bytes")]
    TooLarge(u64),
}

impl FetchError {
    pub fn key(&self) -> &'static str {
        match self {
            FetchError::Network(_) => "fetch.error.network",
            FetchError::Status(_) => "fetch.error.status",
            FetchError::Io(_) => "fetch.error.io",
            FetchError::Hash { .. } => "fetch.error.hash",
            FetchError::Archive(_) => "fetch.error.archive",
            FetchError::TooLarge(_) => "fetch.error.too_large",
        }
    }
}

impl From<io::Error> for FetchError {
    fn from(e: io::Error) -> Self {
        FetchError::Io(e.to_string())
    }
}

/// Progress of a body: bytes so far, and the total when the server said it.
pub type Progress<'a> = &'a mut dyn FnMut(u64, Option<u64>);

/// The network, as the desk uses it. `Send + Sync`: one client per app, used
/// from the blocking pool.
pub trait Http: Send + Sync {
    /// A small body (an API answer, a `.sha256` file), at most `limit` bytes.
    fn get(&self, url: &str, accept: &str, limit: u64) -> Result<Vec<u8>, FetchError>;
    /// A large body, streamed into `out`. Returns the byte count.
    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: Progress<'_>,
    ) -> Result<u64, FetchError>;
    /// One POST of a whole body (the bug report); the answer, at most
    /// `limit` bytes. `timeout` covers the whole exchange.
    fn post(
        &self,
        _url: &str,
        _headers: &[(&str, &str)],
        _body: Vec<u8>,
        _limit: u64,
        _timeout: Duration,
    ) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Network("POST is not supported here".into()))
    }
}

/// Who we say we are. GitHub's API refuses a request without a User-Agent;
/// nothing about the user goes in it.
pub const USER_AGENT: &str = concat!("strategy-desk/", env!("CARGO_PKG_VERSION"));

/// `ureq` with the OS certificate store; `HTTPS_PROXY` / `ALL_PROXY` from the
/// environment are honoured (ureq's default).
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqHttp {
    pub fn new() -> Self {
        // The OS's roots either way: with native-tls, `PlatformVerifier`
        // means the built-in (Windows store) roots.
        #[cfg(windows)]
        let provider = ureq::tls::TlsProvider::NativeTls;
        #[cfg(not(windows))]
        let provider = ureq::tls::TlsProvider::Rustls;
        let tls = ureq::tls::TlsConfig::builder()
            .provider(provider)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent(USER_AGENT)
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            // A 20 MB installer on a slow line: generous, but never forever.
            .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
            .build()
            .into();
        Self { agent }
    }

    fn call(
        &self,
        url: &str,
        accept: &str,
    ) -> Result<ureq::http::Response<ureq::Body>, FetchError> {
        self.agent
            .get(url)
            .header("Accept", accept)
            .call()
            .map_err(|e| match e {
                ureq::Error::StatusCode(c) => FetchError::Status(c),
                ureq::Error::Io(e) => FetchError::Network(e.to_string()),
                other => FetchError::Network(other.to_string()),
            })
    }
}

impl Http for UreqHttp {
    fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        limit: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>, FetchError> {
        let mut req = self
            .agent
            .post(url)
            .config()
            .timeout_global(Some(timeout))
            .build();
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let mut resp = req.send(&body[..]).map_err(|e| match e {
            ureq::Error::StatusCode(c) => FetchError::Status(c),
            ureq::Error::Io(e) => FetchError::Network(e.to_string()),
            other => FetchError::Network(other.to_string()),
        })?;
        let mut buf = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut buf)
            .map_err(|e| FetchError::Network(e.to_string()))?;
        if buf.len() as u64 > limit {
            return Err(FetchError::TooLarge(limit));
        }
        Ok(buf)
    }

    fn get(&self, url: &str, accept: &str, limit: u64) -> Result<Vec<u8>, FetchError> {
        let mut resp = self.call(url, accept)?;
        let mut buf = Vec::new();
        resp.body_mut()
            .as_reader()
            .take(limit + 1)
            .read_to_end(&mut buf)
            .map_err(|e| FetchError::Network(e.to_string()))?;
        if buf.len() as u64 > limit {
            return Err(FetchError::TooLarge(limit));
        }
        Ok(buf)
    }

    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: Progress<'_>,
    ) -> Result<u64, FetchError> {
        let mut resp = self.call(url, "application/octet-stream")?;
        let total = resp.body().content_length();
        let mut reader = resp.body_mut().as_reader();
        copy_with_progress(&mut reader, out, total, progress)
    }
}

/// Copy, reporting at most every 256 KiB (and once at the end).
pub fn copy_with_progress(
    r: &mut dyn Read,
    w: &mut dyn Write,
    total: Option<u64>,
    progress: Progress<'_>,
) -> Result<u64, FetchError> {
    const STEP: u64 = 256 * 1024;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut done, mut reported) = (0u64, 0u64);
    progress(0, total);
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(FetchError::Network(e.to_string())),
        };
        w.write_all(&buf[..n])?;
        done += n as u64;
        if done - reported >= STEP {
            reported = done;
            progress(done, total);
        }
    }
    if reported != done {
        progress(done, total);
    }
    Ok(done)
}

// ------------------------------------------------------------------ hashing

pub type Sha256Sum = [u8; 32];

pub fn sha256(bytes: &[u8]) -> Sha256Sum {
    Sha256::digest(bytes).into()
}

pub fn sha256_file(path: &Path) -> io::Result<Sha256Sum> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(h.finalize().into())
}

pub fn hex(sum: &Sha256Sum) -> String {
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// 64 hex digits, either case.
pub fn parse_hex(s: &str) -> Option<Sha256Sum> {
    let s = s.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in s.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = u8::try_from(hi * 16 + lo).ok()?;
    }
    Some(out)
}

/// A writer that hashes what passes through it.
struct Hashing<W> {
    inner: W,
    h: Sha256,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.h.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

/// Download `url` to `dest`, verified against `want`. A mismatch leaves no
/// file behind under either name.
pub fn download_verified(
    http: &dyn Http,
    url: &str,
    dest: &Path,
    want: &Sha256Sum,
    progress: Progress<'_>,
) -> Result<u64, FetchError> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = part_path(dest);
    let res = (|| {
        let f = std::fs::File::create(&part)?;
        let mut w = Hashing {
            inner: io::BufWriter::new(f),
            h: Sha256::new(),
        };
        let n = http.download(url, &mut w, progress)?;
        w.flush()?;
        let got: Sha256Sum = w.h.finalize().into();
        let file = w
            .inner
            .into_inner()
            .map_err(|e| FetchError::Io(e.error().to_string()))?;
        file.sync_all()?;
        drop(file);
        if &got != want {
            return Err(FetchError::Hash {
                want: hex(want),
                got: hex(&got),
            });
        }
        // Windows: rename over an existing file fails, and the old one is ours.
        let _ = std::fs::remove_file(dest);
        std::fs::rename(&part, dest)?;
        Ok(n)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res
}

// ------------------------------------------------------------------ zip

/// One member of a zip archive (stored or deflated), by its exact name.
/// Enough for a wheel; not a general zip reader (no zip64, no encryption).
pub fn zip_member(archive: &[u8], name: &str) -> Result<Vec<u8>, FetchError> {
    let bad = |m: &str| FetchError::Archive(m.to_string());
    let u16_at = |o: usize| -> Result<u16, FetchError> {
        archive
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| bad("truncated"))
    };
    let u32_at = |o: usize| -> Result<u32, FetchError> {
        archive
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| bad("truncated"))
    };
    // End of central directory: the last PK\5\6 within 64 KiB + 22 of the end.
    let floor = archive.len().saturating_sub(22 + 0xFFFF);
    let eocd = (floor..=archive.len().saturating_sub(22))
        .rev()
        .find(|&i| archive.get(i..i + 4) == Some(b"PK\x05\x06"))
        .ok_or_else(|| bad("no end of central directory"))?;
    let entries = usize::from(u16_at(eocd + 10)?);
    let mut at = u32_at(eocd + 16)? as usize;
    for _ in 0..entries {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("bad central directory"));
        }
        let method = u16_at(at + 10)?;
        let csize = u32_at(at + 20)? as usize;
        let usize_ = u32_at(at + 24)? as usize;
        let (nlen, xlen, clen) = (
            usize::from(u16_at(at + 28)?),
            usize::from(u16_at(at + 30)?),
            usize::from(u16_at(at + 32)?),
        );
        let local = u32_at(at + 42)? as usize;
        let entry_name = archive
            .get(at + 46..at + 46 + nlen)
            .ok_or_else(|| bad("truncated name"))?;
        at += 46 + nlen + xlen + clen;
        if entry_name != name.as_bytes() {
            continue;
        }
        if u32_at(local)? != 0x0403_4b50 {
            return Err(bad("bad local header"));
        }
        let start =
            local + 30 + usize::from(u16_at(local + 26)?) + usize::from(u16_at(local + 28)?);
        let data = archive
            .get(start..start + csize)
            .ok_or_else(|| bad("truncated data"))?;
        let out = match method {
            0 => data.to_vec(),
            8 => {
                let mut out = Vec::with_capacity(usize_);
                flate2::read::DeflateDecoder::new(data)
                    .read_to_end(&mut out)
                    .map_err(|e| FetchError::Archive(e.to_string()))?;
                out
            }
            m => return Err(FetchError::Archive(format!("compression method {m}"))),
        };
        if out.len() != usize_ {
            return Err(bad("size mismatch"));
        }
        return Ok(out);
    }
    Err(FetchError::Archive(format!("no member {name}")))
}

/// The real client, built on first use: a desk that never checks for an
/// update never pays for a TLS setup at start-up (TEAM.md start-up targets).
#[derive(Default)]
pub struct LazyHttp(std::sync::OnceLock<UreqHttp>);

impl LazyHttp {
    fn inner(&self) -> &UreqHttp {
        self.0.get_or_init(UreqHttp::new)
    }
}

impl Http for LazyHttp {
    fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        limit: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>, FetchError> {
        self.inner().post(url, headers, body, limit, timeout)
    }

    fn get(&self, url: &str, accept: &str, limit: u64) -> Result<Vec<u8>, FetchError> {
        self.inner().get(url, accept, limit)
    }

    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: Progress<'_>,
    ) -> Result<u64, FetchError> {
        self.inner().download(url, out, progress)
    }
}

/// The real client, shared.
pub fn default_http() -> Arc<dyn Http> {
    Arc::new(LazyHttp::default())
}

// ------------------------------------------------------------------ fake

/// A scripted network for tests: URL → body or error. Records every request.
#[derive(Default)]
pub struct FakeHttp {
    pub routes: std::sync::Mutex<std::collections::HashMap<String, Result<Vec<u8>, FetchError>>>,
    pub calls: std::sync::Mutex<Vec<String>>,
    /// Every POST: url, headers, body.
    #[allow(clippy::type_complexity)]
    pub posts: std::sync::Mutex<Vec<(String, Vec<(String, String)>, Vec<u8>)>>,
}

impl FakeHttp {
    pub fn route(&self, url: &str, body: Result<Vec<u8>, FetchError>) {
        self.routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(url.to_string(), body);
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn answer(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_string());
        self.routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(url)
            .cloned()
            .unwrap_or(Err(FetchError::Status(404)))
    }
}

impl Http for FakeHttp {
    /// Answered from the route `POST <url>`.
    fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        _limit: u64,
        _timeout: Duration,
    ) -> Result<Vec<u8>, FetchError> {
        self.posts.lock().unwrap_or_else(|e| e.into_inner()).push((
            url.to_string(),
            headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body,
        ));
        self.answer(&format!("POST {url}"))
    }

    fn get(&self, url: &str, _accept: &str, limit: u64) -> Result<Vec<u8>, FetchError> {
        let b = self.answer(url)?;
        if b.len() as u64 > limit {
            return Err(FetchError::TooLarge(limit));
        }
        Ok(b)
    }

    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: Progress<'_>,
    ) -> Result<u64, FetchError> {
        let b = self.answer(url)?;
        let total = Some(b.len() as u64);
        copy_with_progress(&mut b.as_slice(), out, total, progress)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A zip with the given members, deflated or stored (what a wheel is).
    pub(crate) fn make_zip(members: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflate) in members {
            let body = if *deflate {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let crc = {
                let mut c = flate2::Crc::new();
                c.update(data);
                c.sum()
            };
            let off = out.len() as u32;
            let le16 = |v: u16| v.to_le_bytes();
            let le32 = |v: u32| v.to_le_bytes();
            // local header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&le16(20));
            out.extend_from_slice(&le16(0));
            out.extend_from_slice(&le16(method));
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&le32(crc));
            out.extend_from_slice(&le32(body.len() as u32));
            out.extend_from_slice(&le32(data.len() as u32));
            out.extend_from_slice(&le16(name.len() as u16));
            out.extend_from_slice(&le16(3));
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b"xyz");
            out.extend_from_slice(&body);
            // central entry
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&le16(20));
            central.extend_from_slice(&le16(20));
            central.extend_from_slice(&le16(0));
            central.extend_from_slice(&le16(method));
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&le32(crc));
            central.extend_from_slice(&le32(body.len() as u32));
            central.extend_from_slice(&le32(data.len() as u32));
            central.extend_from_slice(&le16(name.len() as u16));
            central.extend_from_slice(&le16(0));
            central.extend_from_slice(&le16(0));
            // disk number, internal and external attributes
            central.extend_from_slice(&[0; 8]);
            central.extend_from_slice(&le32(off));
            central.extend_from_slice(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(b"\x05\x00hello");
        out
    }

    #[test]
    fn hex_round_trips_and_rejects_junk() {
        let s = sha256(b"abc");
        assert_eq!(
            hex(&s),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(parse_hex(&hex(&s)), Some(s));
        assert_eq!(parse_hex(&hex(&s).to_uppercase()), Some(s));
        assert_eq!(parse_hex(" ba78 "), None);
        assert_eq!(parse_hex(&"g".repeat(64)), None);
        assert_eq!(parse_hex(&"ab".repeat(33)), None);
    }

    #[test]
    fn zip_members_stored_and_deflated() {
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let z = make_zip(&[
            ("a/readme.txt", b"hello", false),
            ("a/scripts/uv.exe", &big, true),
        ]);
        assert_eq!(zip_member(&z, "a/readme.txt").unwrap(), b"hello");
        assert_eq!(zip_member(&z, "a/scripts/uv.exe").unwrap(), big);
        assert!(matches!(
            zip_member(&z, "a/scripts/uvx.exe"),
            Err(FetchError::Archive(_))
        ));
        assert!(zip_member(&z[..z.len() / 2], "a/readme.txt").is_err());
        assert!(zip_member(b"not a zip at all", "x").is_err());
        assert!(zip_member(b"", "x").is_err());
    }

    #[test]
    fn a_verified_download_gets_its_name_only_when_the_hash_matches() {
        let d = tempfile::tempdir().unwrap();
        let http = FakeHttp::default();
        let body: Vec<u8> = vec![7u8; 600 * 1024];
        http.route("https://x/f.exe", Ok(body.clone()));
        let dest = d.path().join("up").join("f.exe");
        let mut seen = Vec::new();
        let n = download_verified(
            &http,
            "https://x/f.exe",
            &dest,
            &sha256(&body),
            &mut |a, t| seen.push((a, t)),
        )
        .unwrap();
        assert_eq!(n, body.len() as u64);
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(!part_path(&dest).exists());
        let total = Some(body.len() as u64);
        assert_eq!(seen.first(), Some(&(0, total)));
        assert_eq!(seen.last(), Some(&(body.len() as u64, total)));
        assert!(seen.len() >= 3 && seen.len() <= 5, "throttled: {seen:?}");

        // A wrong hash: nothing under either name, the old good file removed
        // only by a successful replace (here: it stays, untouched).
        let other = d.path().join("g.exe");
        let e = download_verified(&http, "https://x/f.exe", &other, &[0; 32], &mut |_, _| {})
            .unwrap_err();
        assert_eq!(e.key(), "fetch.error.hash");
        assert!(!other.exists() && !part_path(&other).exists());
        // A network error: same.
        let e = download_verified(&http, "https://x/none", &other, &[0; 32], &mut |_, _| {})
            .unwrap_err();
        assert_eq!(e, FetchError::Status(404));
        assert!(!part_path(&other).exists());
        assert_eq!(sha256_file(&dest).unwrap(), sha256(&body));
    }

    #[test]
    fn small_gets_are_capped() {
        let http = FakeHttp::default();
        http.route("https://x/j", Ok(vec![b'a'; 10]));
        assert_eq!(http.get("https://x/j", "*/*", 10).unwrap().len(), 10);
        assert_eq!(
            http.get("https://x/j", "*/*", 9).unwrap_err(),
            FetchError::TooLarge(9)
        );
        assert_eq!(http.calls(), ["https://x/j", "https://x/j"]);
    }
}
