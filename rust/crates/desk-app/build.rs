//! Stamps the git commit into the crate (`DESK_GIT_SHA`), for the journal's
//! `session_start` line. `DESK_GIT_SHA` in the environment wins (a release
//! build from a tarball); no git = "unknown". Only files that exist are
//! watched: a `rerun-if-changed` on a missing path reruns on every build.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

fn watch(p: &Path) {
    if p.exists() {
        println!("cargo:rerun-if-changed={}", p.display());
    }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DESK_GIT_SHA");
    let sha = std::env::var("DESK_GIT_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| git(&["rev-parse", "--short=12", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    // HEAD moves on a checkout; the branch ref (loose or packed) on a commit.
    if let Some(dir) = git(&["rev-parse", "--git-dir"]).map(PathBuf::from) {
        let head = dir.join("HEAD");
        watch(&head);
        let common = git(&["rev-parse", "--git-common-dir"])
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.clone());
        if let Some(r) = std::fs::read_to_string(&head)
            .ok()
            .and_then(|h| h.strip_prefix("ref: ").map(|r| r.trim().to_string()))
        {
            watch(&common.join(r));
        }
        watch(&common.join("packed-refs"));
    }
    println!("cargo:rustc-env=DESK_GIT_SHA={sha}");
}
