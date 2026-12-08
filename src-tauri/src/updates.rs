//! Finds out whether a newer Nil Agent has been released, from the project's
//! releases on GitHub. Nothing about you is sent: it is one request for the
//! newest release, the same for everyone.

use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::Value;

const LATEST: &str = "https://api.github.com/repos/Nulliance/nil/releases/latest";
/// Where release pages are; nothing else is opened from here.
pub const RELEASES: &str = "https://github.com/Nulliance/nil/releases/";

/// A newer release.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    /// The release's page, where its installers are.
    pub url: String,
    /// What changed, as the release says.
    pub notes: String,
}

/// The numbers of a version such as `v1.2.3`, without any `-beta` after them.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

/// Whether `latest` is newer than `current`.
fn is_newer(current: &str, latest: &str) -> bool {
    match (numbers(current), numbers(latest)) {
        (Some(now), Some(out)) => out > now,
        _ => false,
    }
}

/// The newest release, if it is newer than this app.
pub async fn check(http: &reqwest::Client) -> Result<Option<Update>> {
    let response = http
        .get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    // No release has been published yet
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(anyhow!("GitHub answered {}", response.status()));
    }
    let release: Value = response.json().await?;
    Ok(read(&release, env!("CARGO_PKG_VERSION")))
}

fn read(release: &Value, current: &str) -> Option<Update> {
    let tag = release.get("tag_name")?.as_str()?;
    let url = release.get("html_url")?.as_str()?;
    if !url.starts_with(RELEASES) || !is_newer(current, tag) {
        return None;
    }
    let notes = release
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(2_000)
        .collect();
    Some(Update {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        url: url.to_string(),
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_newer_release_from_this_project_counts() {
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(is_newer("0.1.9", "0.1.10"));
        assert!(!is_newer("0.2.0", "v0.2.0"));
        assert!(!is_newer("1.0.0", "v0.9.9"));
        assert!(!is_newer("0.1.0", "nightly"));

        let release = |tag: &str, url: &str| json!({ "tag_name": tag, "html_url": url, "body": "Fixes" });
        let found = read(&release("v0.3.0", "https://github.com/Nulliance/nil/releases/tag/v0.3.0"), "0.1.0");
        assert_eq!(found.map(|u| u.version), Some("0.3.0".into()));
        assert!(read(&release("v0.3.0", "https://example.com/evil"), "0.1.0").is_none());
        assert!(read(&release("v0.1.0", "https://github.com/Nulliance/nil/releases/tag/v0.1.0"), "0.1.0").is_none());
    }
}
