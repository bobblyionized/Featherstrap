//! Finding out which Roblox version is current and where to download it from.

use anyhow::{anyhow, Context};
use serde::Deserialize;
use std::time::Duration;

pub const DEFAULT_CHANNEL: &str = "production";

const VERSION_HOSTS: [&str; 2] = ["https://clientsettingscdn.roblox.com", "https://clientsettings.roblox.com"];
const CDN_HOSTS: [&str; 4] = [
    "https://setup.rbxcdn.com",
    "https://setup-aws.rbxcdn.com",
    "https://setup-ak.rbxcdn.com",
    "https://roblox-setup.cachefly.net",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientVersion {
    /// Human version, e.g. "0.749.0.7491426".
    pub version: String,
    /// Folder/package id, e.g. "version-824aa25849794d67".
    pub client_version_upload: String,
}

pub fn client() -> anyhow::Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("Featherstrap")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()?)
}

fn is_default(channel: &str) -> bool {
    channel.is_empty() || channel.eq_ignore_ascii_case(DEFAULT_CHANNEL) || channel.eq_ignore_ascii_case("live")
}

fn version_path(channel: &str) -> String {
    if is_default(channel) {
        "/v2/client-version/WindowsPlayer".to_string()
    } else {
        format!("/v2/client-version/WindowsPlayer/channel/{channel}")
    }
}

/// Returns the latest version and the channel it actually came from. A channel Roblox
/// refuses (401/403/404) falls back to production, as Bloxstrap does.
pub fn latest(http: &reqwest::blocking::Client, channel: &str) -> anyhow::Result<(ClientVersion, String)> {
    let mut last_err = anyhow!("no version host answered");
    for host in VERSION_HOSTS {
        let url = format!("{host}{}", version_path(channel));
        match http.get(&url).timeout(Duration::from_secs(15)).send() {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    let v: ClientVersion = resp.json().context("version reply was not the expected JSON")?;
                    if !valid_version_id(&v.client_version_upload) {
                        return Err(anyhow!("version reply had an unexpected id: {}", v.client_version_upload));
                    }
                    return Ok((v, if is_default(channel) { DEFAULT_CHANNEL.into() } else { channel.to_string() }));
                }
                if !is_default(channel) && matches!(status.as_u16(), 401 | 403 | 404) {
                    crate::log(format!("channel {channel} refused ({status}); using production"));
                    return latest(http, DEFAULT_CHANNEL);
                }
                last_err = anyhow!("{url} answered {status}");
            }
            Err(e) => last_err = anyhow!("{url}: {e}"),
        }
    }
    Err(last_err)
}

/// Version ids become folder names and URL parts, so be strict about their shape.
pub fn valid_version_id(id: &str) -> bool {
    id.strip_prefix("version-")
        .map(|hex| (8..=32).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or(false)
}

/// Base URL that package names are appended to, for the first CDN host that answers.
pub fn package_base(http: &reqwest::blocking::Client, channel: &str, version: &str) -> anyhow::Result<String> {
    let prefix = if is_default(channel) { String::new() } else { format!("/channel/{}", channel.to_lowercase()) };
    let mut last_err = anyhow!("no download host answered");
    for host in CDN_HOSTS {
        let base = format!("{host}{prefix}/{version}-");
        match http.head(format!("{base}rbxPkgManifest.txt")).timeout(Duration::from_secs(10)).send() {
            Ok(r) if r.status().is_success() => return Ok(base),
            Ok(r) => last_err = anyhow!("{host} answered {}", r.status()),
            Err(e) => last_err = anyhow!("{host}: {e}"),
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ids_are_checked() {
        assert!(valid_version_id("version-824aa25849794d67"));
        assert!(!valid_version_id("version-../../x"));
        assert!(!valid_version_id("824aa25849794d67"));
        assert!(!valid_version_id("version-"));
    }

    #[test]
    fn channel_paths() {
        assert_eq!(version_path("production"), "/v2/client-version/WindowsPlayer");
        assert_eq!(version_path("LIVE"), "/v2/client-version/WindowsPlayer");
        assert_eq!(version_path("zbeta"), "/v2/client-version/WindowsPlayer/channel/zbeta");
    }

    #[test]
    fn parses_version_reply() {
        let v: ClientVersion = serde_json::from_str(
            r#"{"version":"0.749.0.7491426","clientVersionUpload":"version-824aa25849794d67","bootstrapperVersion":"1, 6, 0, 7491426"}"#,
        )
        .unwrap();
        assert_eq!(v.client_version_upload, "version-824aa25849794d67");
    }
}
