//! The update check. It runs only when the user clicks for it: nothing in MINK contacts the network on its own.
//!
//! The check reads the latest release from the project's GitHub releases feed. To get a new setup file it downloads
//! the file and its `.sha256` next to it, and refuses to keep the file unless its SHA-256 matches. Only addresses under
//! `https://github.com/p4inz-code/mink/releases/download/` are followed, whatever the feed says.

use std::fs;
use std::path::{Path, PathBuf};

use super::host::Host;
use super::json::{self, Value};
use crate::package::sha256;
use crate::package::version::Version;

/// The releases feed (GitHub's API for the latest release).
pub const FEED: &str = "https://api.github.com/repos/p4inz-code/mink/releases/latest";
/// The only place a setup file is downloaded from.
const DOWNLOAD_PREFIX: &str = "https://github.com/p4inz-code/mink/releases/download/";

/// The newest release the feed names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The version, such as `1.1.0`.
    pub version: String,
    /// The release page for people.
    pub page: String,
    /// The setup file, when the release has one.
    pub setup: Option<Asset>,
}

/// A downloadable file of a release and the file that holds its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// The file name.
    pub name: String,
    /// Its address.
    pub url: String,
    /// The address of `<name>.sha256`.
    pub sha_url: String,
}

/// Reads GitHub's "latest release" document.
pub fn parse_release(text: &str) -> Result<Release, String> {
    let root = json::parse(text).ok_or("the releases feed is not valid JSON")?;
    let tag = root.get("tag_name").and_then(Value::as_str).ok_or("the releases feed has no tag_name")?;
    let version = tag.trim_start_matches('v').to_string();
    if Version::parse(&version).is_err() {
        return Err(format!("the latest release is named '{tag}', which is not a version"));
    }
    let page = root.get("html_url").and_then(Value::as_str).unwrap_or("").to_string();
    let mut files: Vec<(String, String)> = Vec::new();
    if let Some(Value::List(assets)) = root.get("assets") {
        for asset in assets {
            if let (Some(name), Some(url)) =
                (asset.get("name").and_then(Value::as_str), asset.get("browser_download_url").and_then(Value::as_str))
            {
                files.push((name.to_string(), url.to_string()));
            }
        }
    }
    let setup = files
        .iter()
        .find(|(name, url)| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".exe") && lower.contains("setup") && url.starts_with(DOWNLOAD_PREFIX)
        })
        .and_then(|(name, url)| {
            let sha_name = format!("{name}.sha256");
            files
                .iter()
                .find(|(n, u)| *n == sha_name && u.starts_with(DOWNLOAD_PREFIX))
                .map(|(_, sha_url)| Asset { name: name.clone(), url: url.clone(), sha_url: sha_url.clone() })
        });
    Ok(Release { version, page, setup })
}

/// Whether `latest` is a newer version than `current`.
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (Version::parse(current), Version::parse(latest)) {
        (Ok(current), Ok(latest)) => latest > current,
        _ => false,
    }
}

/// Asks the feed for the latest release.
pub fn latest(host: &dyn Host) -> Result<Release, String> {
    let bytes = host.fetch(FEED)?;
    let text = String::from_utf8(bytes).map_err(|_| "the releases feed is not text".to_string())?;
    parse_release(&text)
}

/// The first 64 hex digits in a `.sha256` file (`<hash>` or `<hash>  <name>`).
pub fn read_hash(text: &str) -> Option<String> {
    let first = text.split_whitespace().next()?.to_ascii_lowercase();
    (first.len() == 64 && first.chars().all(|c| c.is_ascii_hexdigit())).then_some(first)
}

/// Downloads the setup file of `release` into `folder` and keeps it only when its SHA-256 matches.
pub fn download(host: &dyn Host, release: &Release, folder: &Path) -> Result<PathBuf, String> {
    let asset = release.setup.as_ref().ok_or("this release has no setup file with a .sha256 beside it")?;
    if !asset.name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) || asset.name.starts_with('.') {
        return Err("the setup file has a name that is not allowed".to_string());
    }
    let sha_text = String::from_utf8(host.fetch(&asset.sha_url)?).map_err(|_| "the .sha256 file is not text".to_string())?;
    let expected = read_hash(&sha_text).ok_or("the .sha256 file does not hold a SHA-256")?;
    let bytes = host.fetch(&asset.url)?;
    let actual = sha256::hex_digest(&bytes);
    if actual != expected {
        return Err(format!("the downloaded file does not match its SHA-256 (expected {expected}, got {actual}); it was not saved"));
    }
    fs::create_dir_all(folder).map_err(|e| format!("cannot create '{}': {e}", folder.display()))?;
    let target = folder.join(&asset.name);
    fs::write(&target, &bytes).map_err(|e| format!("cannot write '{}': {e}", target.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED_TEXT: &str = r#"{"tag_name":"v1.1.0","html_url":"https://github.com/p4inz-code/mink/releases/tag/v1.1.0","assets":[
        {"name":"mink-Setup-1.1.0.exe","browser_download_url":"https://github.com/p4inz-code/mink/releases/download/v1.1.0/mink-Setup-1.1.0.exe"},
        {"name":"mink-Setup-1.1.0.exe.sha256","browser_download_url":"https://github.com/p4inz-code/mink/releases/download/v1.1.0/mink-Setup-1.1.0.exe.sha256"},
        {"name":"notes.txt","browser_download_url":"https://github.com/p4inz-code/mink/releases/download/v1.1.0/notes.txt"}]}"#;

    #[test]
    fn the_feed_is_read_and_only_trusted_addresses_are_followed() {
        let release = parse_release(FEED_TEXT).unwrap();
        assert_eq!(release.version, "1.1.0");
        let asset = release.setup.unwrap();
        assert_eq!(asset.name, "mink-Setup-1.1.0.exe");
        assert!(asset.sha_url.ends_with(".exe.sha256"));

        // An address somewhere else, or a missing .sha256, means no download is offered.
        let elsewhere = FEED_TEXT.replace("github.com/p4inz-code/mink/releases/download/v1.1.0/mink-Setup-1.1.0.exe\"", "evil.example/mink-Setup-1.1.0.exe\"");
        assert!(parse_release(&elsewhere).unwrap().setup.is_none());
        let no_hash = FEED_TEXT.replace("mink-Setup-1.1.0.exe.sha256\"", "other.txt\"");
        assert!(parse_release(&no_hash).unwrap().setup.is_none());
        assert!(parse_release("nope").is_err());
        assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_err());
    }

    #[test]
    fn versions_compare_as_numbers_and_hash_files_are_read_strictly() {
        assert!(is_newer("1.0.9", "1.0.10"));
        assert!(is_newer("1.0.7", "v1.1.0".trim_start_matches('v')));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.2.0", "1.1.9"));
        assert!(!is_newer("1.0.0", "garbage"));
        let hash = "a".repeat(64);
        assert_eq!(read_hash(&format!("{hash}  mink-Setup.exe\n")), Some(hash.clone()));
        assert_eq!(read_hash(&hash.to_uppercase()), Some(hash));
        assert_eq!(read_hash("short"), None);
        assert_eq!(read_hash(&"z".repeat(64)), None);
    }
}
