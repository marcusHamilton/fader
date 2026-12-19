//! Updates: what a release looks like, whether it's newer, and checking a
//! download before it replaces Fader. The platform layers only fetch bytes
//! and swap the program file.
//!
//! Every push to `main` builds a release with a `latest.json` manifest that
//! lists each platform's file, its size and its SHA-256. Fader fetches the
//! manifest over HTTPS, and only installs a file whose size and hash match.

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// This build's number, set by CI (`FADER_BUILD`). Local builds are 0.
pub fn current_build() -> u64 {
    option_env!("FADER_BUILD")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0)
}

/// The repository this build came from, set by CI (`FADER_REPO`), so forks
/// update from themselves. Local builds have none and don't check.
pub fn build_repo() -> Option<&'static str> {
    option_env!("FADER_REPO").filter(|r| !r.is_empty())
}

/// "Fader 0.1.0 (build 12)", or "(local build)" for one made by hand.
pub fn version_text() -> String {
    match current_build() {
        0 => format!("Fader {} (local build)", env!("CARGO_PKG_VERSION")),
        b => format!("Fader {} (build {b})", env!("CARGO_PKG_VERSION")),
    }
}

/// Which file in a release is for this system.
pub const PLATFORM: &str = if cfg!(windows) {
    "windows-x64"
} else {
    "linux-x64"
};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Asset {
    pub platform: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Manifest {
    pub build: u64,
    pub version: String,
    #[serde(default)]
    pub commit: String,
    /// One line about what changed (the commit's title).
    #[serde(default)]
    pub notes: String,
    pub assets: Vec<Asset>,
    /// GitHub's description of the release the manifest came from.
    #[serde(skip)]
    pub release_json: String,
}

impl Manifest {
    pub fn parse(json: &str) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(json)
            .map_err(|e| format!("The update information couldn't be read ({e})."))?;
        for a in &m.assets {
            let hex_ok = a.sha256.len() == 64 && a.sha256.bytes().all(|b| b.is_ascii_hexdigit());
            if !hex_ok || a.name.contains(['/', '\\']) || a.name.is_empty() {
                return Err("The update information has a bad file entry.".into());
            }
        }
        Ok(m)
    }

    pub fn asset(&self) -> Option<&Asset> {
        self.assets.iter().find(|a| a.platform == PLATFORM)
    }

    /// Newer than the running build. A local build (0) takes any release.
    pub fn is_newer_than(&self, build: u64) -> bool {
        self.build > build
    }

    pub fn label(&self) -> String {
        format!("{} (build {})", self.version, self.build)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Checks a download against its manifest entry before it's installed.
pub fn verify(bytes: &[u8], asset: &Asset) -> Result<(), String> {
    if bytes.len() as u64 != asset.size {
        return Err(format!(
            "The download was {} bytes, not the {} expected, so it wasn't installed.",
            bytes.len(),
            asset.size
        ));
    }
    if !sha256_hex(bytes).eq_ignore_ascii_case(&asset.sha256) {
        return Err("The download didn't match its checksum, so it wasn't installed.".into());
    }
    Ok(())
}

/// How to fetch a release file. Public repositories serve files from a plain
/// link; private ones need a read-only token and the GitHub API.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub repo: String,
    pub token: Option<String>,
}

/// Where to update from: the settings' repo, else the one this build came
/// from. `None` for a build made by hand with no repo set.
pub fn source(config_repo: &str, token: Option<String>) -> Option<Source> {
    let repo = if config_repo.is_empty() {
        build_repo()?.to_string()
    } else {
        config_repo.to_string()
    };
    Some(Source {
        repo,
        token: token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()),
    })
}

/// How often to look for a new version, and how long after starting.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
pub const FIRST_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

/// One HTTP GET: the address and the headers to send with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Get {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

impl Source {
    fn api(&self, path: &str, accept: &str) -> Get {
        let mut headers = vec![
            ("Accept".into(), accept.into()),
            ("User-Agent".into(), "Fader-updater".into()),
            ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
        ];
        if let Some(t) = &self.token {
            headers.push(("Authorization".into(), format!("Bearer {t}")));
        }
        Get {
            url: format!("https://api.github.com/repos/{}{path}", self.repo),
            headers,
        }
    }

    /// The newest release, as GitHub describes it (JSON with its files).
    pub fn latest_release(&self) -> Get {
        self.api("/releases/latest", "application/vnd.github+json")
    }

    /// One file of that release, by the id GitHub gave it.
    pub fn asset_download(&self, asset_id: u64) -> Get {
        self.api(
            &format!("/releases/assets/{asset_id}"),
            "application/octet-stream",
        )
    }
}

/// Finds a file's id in GitHub's description of a release.
pub fn release_asset_id(release_json: &str, name: &str) -> Option<u64> {
    let v: serde_json::Value = serde_json::from_str(release_json).ok()?;
    v.get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))?
        .get("id")?
        .as_u64()
}

/// Turns a failed request into words for the Settings page.
pub fn http_problem(status: u32, private_hint: bool) -> String {
    match status {
        401 | 403 if private_hint => {
            "GitHub refused the update token. Check it hasn't expired.".into()
        }
        404 if private_hint => "No release found yet, or the token can't see the repository.".into(),
        404 => "No release found. If the repository is private, Fader needs a read-only token (see SETUP.md).".into(),
        _ => format!("GitHub answered with an error ({status}). Try again later."),
    }
}

/// One HTTP GET done by the platform: status code and body, following
/// redirects without sending the token on to another host.
pub type Fetch<'a> = &'a dyn Fn(&Get) -> Result<(u32, Vec<u8>), String>;

fn fetch_ok(fetch: Fetch, g: &Get, private: bool) -> Result<Vec<u8>, String> {
    match fetch(g)? {
        (200, body) => Ok(body),
        (status, _) => Err(http_problem(status, private)),
    }
}

/// Looks for a newer release. `None` means this build is the newest.
pub fn check(fetch: Fetch, src: &Source, build: u64) -> Result<Option<Manifest>, String> {
    let private = src.token.is_some();
    let release = fetch_ok(fetch, &src.latest_release(), private)?;
    let release = String::from_utf8_lossy(&release);
    let id = release_asset_id(&release, "latest.json")
        .ok_or("The newest release has no update information.")?;
    let json = fetch_ok(fetch, &src.asset_download(id), private)?;
    let m = Manifest::parse(&String::from_utf8_lossy(&json))?;
    if m.asset().is_none() {
        return Err(format!("The newest release has no file for {PLATFORM}."));
    }
    // Keep the release's file ids for the download.
    Ok(m.is_newer_than(build).then(|| Manifest {
        release_json: release.into_owned(),
        ..m
    }))
}

/// Downloads this platform's file and checks it. Only checked bytes come back.
pub fn download(fetch: Fetch, src: &Source, m: &Manifest) -> Result<Vec<u8>, String> {
    let asset = m.asset().ok_or("No file for this system.")?;
    let id = release_asset_id(&m.release_json, &asset.name)
        .ok_or("The release is missing the file it lists.")?;
    let bytes = fetch_ok(fetch, &src.asset_download(id), src.token.is_some())?;
    verify(&bytes, asset)?;
    Ok(bytes)
}

/// Where an update check stands, for the Settings page.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Manifest),
    Installing,
    Failed(String),
    /// This build has no repository to update from (made by hand).
    Off,
}

impl Status {
    pub fn text(&self) -> String {
        match self {
            Status::Idle => "Not checked yet".into(),
            Status::Checking => "Checking…".into(),
            Status::UpToDate => "You have the newest version".into(),
            Status::Available(m) => format!("{} is ready to install", m.label()),
            Status::Installing => "Installing…".into(),
            Status::Failed(e) => e.clone(),
            Status::Off => "This build was made by hand and doesn't update".into(),
        }
    }

    /// The button's label, if there's something to press.
    pub fn action(&self) -> Option<&'static str> {
        match self {
            Status::Idle | Status::UpToDate | Status::Failed(_) => Some("Check now"),
            Status::Available(_) => Some("Update now"),
            Status::Checking | Status::Installing | Status::Off => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"{"build": 14, "version": "0.1.0", "commit": "abc123",
        "notes": "Tighter sync",
        "assets": [
          {"platform": "windows-x64", "name": "fader.exe", "size": 5,
           "sha256": "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"},
          {"platform": "linux-x64", "name": "fader", "size": 5,
           "sha256": "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"}]}"#;

    #[test]
    fn reads_a_manifest_and_picks_this_platform() {
        let m = Manifest::parse(MANIFEST).unwrap();
        assert_eq!(m.label(), "0.1.0 (build 14)");
        assert_eq!(m.asset().unwrap().platform, PLATFORM);
        assert!(m.is_newer_than(13));
        assert!(!m.is_newer_than(14));
        assert!(m.is_newer_than(0), "a local build takes any release");
    }

    #[test]
    fn checks_downloads() {
        let m = Manifest::parse(MANIFEST).unwrap();
        let a = m.asset().unwrap();
        assert!(verify(b"hello", a).is_ok());
        assert!(verify(b"hellO", a).unwrap_err().contains("checksum"));
        assert!(verify(b"hello!", a).unwrap_err().contains("bytes"));
    }

    #[test]
    fn rejects_bad_entries() {
        let bad = MANIFEST.replace("\"fader.exe\"", "\"../fader.exe\"");
        assert!(Manifest::parse(&bad).is_err());
        let bad = MANIFEST.replacen("2cf24d", "zzzzzz", 1);
        assert!(Manifest::parse(&bad).is_err());
        assert!(Manifest::parse("{}").is_err());
    }

    #[test]
    fn requests_for_private_and_public_repos() {
        let public = Source {
            repo: "someone/fader".into(),
            token: None,
        };
        let g = public.latest_release();
        assert_eq!(
            g.url,
            "https://api.github.com/repos/someone/fader/releases/latest"
        );
        assert!(!g.headers.iter().any(|(k, _)| k == "Authorization"));
        let private = Source {
            token: Some("tok".into()),
            ..public
        };
        let g = private.asset_download(7);
        assert!(g.url.ends_with("/releases/assets/7"));
        assert!(g
            .headers
            .contains(&("Authorization".into(), "Bearer tok".into())));
        assert!(g
            .headers
            .contains(&("Accept".into(), "application/octet-stream".into())));
        let release = r#"{"assets":[{"name":"latest.json","id":5},{"name":"fader","id":6}]}"#;
        assert_eq!(release_asset_id(release, "fader"), Some(6));
        assert_eq!(release_asset_id(release, "nope"), None);
    }

    #[test]
    fn checks_and_downloads_through_a_fetcher() {
        let body = b"hello".to_vec();
        let release = r#"{"assets":[{"name":"latest.json","id":1},{"name":"fader.exe","id":2},{"name":"fader","id":3}]}"#;
        let fetch = |g: &Get| -> Result<(u32, Vec<u8>), String> {
            Ok(if g.url.ends_with("/releases/latest") {
                (200, release.as_bytes().to_vec())
            } else if g.url.ends_with("/assets/1") {
                (200, MANIFEST.as_bytes().to_vec())
            } else {
                (200, body.clone())
            })
        };
        let src = Source {
            repo: "a/b".into(),
            token: None,
        };
        assert!(
            check(&fetch, &src, 14).unwrap().is_none(),
            "same build: nothing to do"
        );
        let m = check(&fetch, &src, 3).unwrap().expect("newer");
        assert_eq!(download(&fetch, &src, &m).unwrap(), b"hello");

        let tampered = |g: &Get| -> Result<(u32, Vec<u8>), String> {
            if g.url.ends_with("/assets/2") || g.url.ends_with("/assets/3") {
                Ok((200, b"hellx".to_vec()))
            } else {
                fetch(g)
            }
        };
        assert!(download(&tampered, &src, &m).is_err());
        let denied = |_: &Get| -> Result<(u32, Vec<u8>), String> { Ok((404, Vec::new())) };
        assert!(check(&denied, &src, 0).unwrap_err().contains("token"));
    }

    #[test]
    fn status_words() {
        assert_eq!(Status::Idle.action(), Some("Check now"));
        assert_eq!(Status::Checking.action(), None);
        let m = Manifest::parse(MANIFEST).unwrap();
        assert_eq!(Status::Available(m).action(), Some("Update now"));
        assert!(version_text().starts_with("Fader "));
    }
}
