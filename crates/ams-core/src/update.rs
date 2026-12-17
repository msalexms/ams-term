//! "Is there a newer version?" — asks GitHub's public releases API. Nothing about the user or
//! their machine is sent (a generic User-Agent only).

use std::process::Command;

pub const RELEASES_API: &str = "https://api.github.com/repos/msalexms/ams-term/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub page_url: String,
    pub download_url: Option<String>,
    pub notes: String,
}

/// `1.2.3` / `v1.2.3` → `[1,2,3]`; anything non-numeric is ignored after the first break.
fn parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map_while(|p| p.parse::<u64>().ok())
        .collect()
}

/// True when `latest` is strictly newer than `current`.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (a, b) = (parts(latest), parts(current));
    let n = a.len().max(b.len());
    for i in 0..n {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// Reads the JSON GitHub returns for `releases/latest`.
pub fn parse_release(json: &str) -> anyhow::Result<Release> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow::anyhow!("no tag_name in the response"))?;
    let download_url = v["assets"].as_array().and_then(|a| {
        a.iter()
            .filter_map(|x| x["browser_download_url"].as_str())
            .find(|u| u.ends_with(".exe"))
            .map(str::to_string)
    });
    Ok(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        page_url: v["html_url"].as_str().unwrap_or("https://github.com/msalexms/ams-term/releases").to_string(),
        download_url,
        notes: v["body"].as_str().unwrap_or("").to_string(),
    })
}

/// Blocking: run it on a worker thread. Uses the `curl` that ships with Windows 10+ so the app
/// needs no HTTP stack of its own.
pub fn fetch_latest() -> anyhow::Result<Release> {
    let mut cmd = Command::new("curl");
    cmd.args(["-sSL", "--max-time", "15", "-H", "User-Agent: ams-term-update-check", "-H", "Accept: application/vnd.github+json", RELEASES_API]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| anyhow::anyhow!("could not run curl: {e}"))?;
    if !out.status.success() {
        anyhow::bail!("could not reach GitHub ({})", String::from_utf8_lossy(&out.stderr).trim());
    }
    parse_release(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.4.15", "0.4.14"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.99.99"));
        assert!(!is_newer("0.4.14", "0.4.14"));
        assert!(!is_newer("0.4.13", "0.4.14"));
        assert!(!is_newer("garbage", "0.4.14"));
    }

    #[test]
    fn parses_a_github_release() {
        let j = r#"{"tag_name":"v0.5.0","html_url":"https://github.com/x/y/releases/tag/v0.5.0","body":"hi",
            "assets":[{"browser_download_url":"https://x/readme.txt"},{"browser_download_url":"https://x/ams-term-setup-0.5.0-x64.exe"}]}"#;
        let r = parse_release(j).unwrap();
        assert_eq!(r.version, "0.5.0");
        assert_eq!(r.download_url.as_deref(), Some("https://x/ams-term-setup-0.5.0-x64.exe"));
        assert!(parse_release("{}").is_err());
        assert!(parse_release("not json").is_err());
    }
}
