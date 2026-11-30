//! `Command::OpenUrl`: a page in the default browser, from an allowlist
//! only (CONTRACTS «Решения владельца», 30.11): TradingView's site and the
//! owner's GitHub. Anything else is refused and logged.

/// `https://www.tradingview.com/…`, `https://tradingview.com/…`,
/// `https://github.com/Miha21222/…`. Nothing else: no other scheme, host,
/// user info, port or look-alike host.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\')
    {
        return false;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    match host {
        "www.tradingview.com" | "tradingview.com" => true,
        "github.com" => path == "/Miha21222" || path.starts_with("/Miha21222/"),
        _ => false,
    }
}

/// Open it, if allowed. Returns whether a browser was asked.
pub fn open(url: &str) -> bool {
    if !allowed(url) {
        tracing::warn!(url, "open_url: not in the allowlist, refused");
        return false;
    }
    // rundll32's protocol handler takes the URL as ONE argument: no shell,
    // no `start ""` quoting of «&».
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match cmd.spawn() {
        Ok(_) => {
            tracing::info!(url, "open_url: opened");
            true
        }
        Err(e) => {
            tracing::error!(url, error = %e, "open_url: cannot start the browser");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_allowlist() {
        for ok in [
            "https://www.tradingview.com/desktop/",
            "https://tradingview.com/",
            "https://tradingview.com",
            "https://github.com/Miha21222/strategy-desk/releases",
            "https://github.com/Miha21222",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://www.tradingview.com/desktop/",
            "https://www.tradingview.com.evil.example/",
            "https://evil.example/?https://www.tradingview.com/",
            "https://user@www.tradingview.com/",
            "https://www.tradingview.com:8443/",
            "https://github.com/someone-else/x",
            "https://github.com/Miha21222x/repo",
            "file:///C:/Windows/system32/calc.exe",
            "https://www.tradingview.com/ & calc",
            "javascript:alert(1)",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }
}
