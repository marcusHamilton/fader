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

/// Reads the read-only token for a private repository from `dir`, from a file
/// called `update-token` (or `update-token.txt`, as Notepad may save it).
/// Kept out of the settings file so an export never carries it.
pub fn read_token(dir: &std::path::Path) -> Option<String> {
    let text = ["update-token", "update-token.txt"]
        .iter()
        .find_map(|n| std::fs::read_to_string(dir.join(n)).ok())?;
    let t = text.trim_start_matches('\u{feff}').trim();
    let ok =
        !t.is_empty() && t.len() <= 255 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    ok.then(|| t.to_string())
}

/// How often to look for a new version, and how long after starting.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
pub const FIRST_CHECK: std::time::Duration = std::time::Duration::from_secs(60);

/// One HTTPS request: the address, the headers to send with it, and for a
/// POST its form body (`a=1&b=2`). Without a form it's a GET.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub form: Option<String>,
}

impl Source {
    fn api(&self, path: &str, accept: &str) -> Request {
        let mut headers = vec![
            ("Accept".into(), accept.into()),
            ("User-Agent".into(), "Fader-updater".into()),
            ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
        ];
        if let Some(t) = &self.token {
            headers.push(("Authorization".into(), format!("Bearer {t}")));
        }
        Request {
            url: format!("https://api.github.com/repos/{}{path}", self.repo),
            headers,
            form: None,
        }
    }

    /// The newest release, as GitHub describes it (JSON with its files).
    pub fn latest_release(&self) -> Request {
        self.api("/releases/latest", "application/vnd.github+json")
    }

    /// One file of that release, by the id GitHub gave it.
    pub fn asset_download(&self, asset_id: u64) -> Request {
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

fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !host.contains(['@', ':'])).then_some(host)
}

/// The request for a redirect GitHub answered with. Only HTTPS is followed,
/// and the token is dropped when the redirect leaves the host it was for,
/// so file hosts never see it. Both platforms follow redirects through this.
pub fn follow(g: &Request, location: &str) -> Result<Request, String> {
    let from = host_of(&g.url).ok_or("The update address isn't valid.")?;
    let url = if location.starts_with('/') && !location.starts_with("//") {
        format!("https://{from}{location}")
    } else {
        location.to_string()
    };
    let to = host_of(&url).ok_or("GitHub redirected the update somewhere that isn't HTTPS.")?;
    let headers = g
        .headers
        .iter()
        .filter(|(k, _)| to.eq_ignore_ascii_case(from) || !k.eq_ignore_ascii_case("Authorization"))
        .cloned()
        .collect();
    // A redirect is always fetched with GET.
    Ok(Request {
        url,
        headers,
        form: None,
    })
}

/// What one HTTP GET got back, before any redirect is followed.
pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
    /// The Location header of a redirect.
    pub location: Option<String>,
}

/// How many redirects one fetch follows before giving up.
const MAX_REDIRECTS: usize = 5;

/// Runs `get_once` and follows redirects through `follow`, so neither
/// platform has its own redirect rules.
pub fn fetch_following(
    g: &Request,
    get_once: impl Fn(&Request) -> Result<Response, String>,
) -> Result<(u32, Vec<u8>), String> {
    let mut g = g.clone();
    for _ in 0..=MAX_REDIRECTS {
        let response = get_once(&g)?;
        match response.location {
            Some(location) if (300..400).contains(&response.status) => {
                g = follow(&g, &location)?;
            }
            _ => return Ok((response.status, response.body)),
        }
    }
    Err("Too many redirects.".into())
}

/// The most a release file may be; anything bigger isn't Fader.
pub const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;

/// One HTTP GET done by the platform: status code and body, following
/// redirects without sending the token on to another host.
pub type Fetch<'a> = &'a dyn Fn(&Request) -> Result<(u32, Vec<u8>), String>;

fn fetch_ok(fetch: Fetch, g: &Request, private: bool) -> Result<Vec<u8>, String> {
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

/// When to check, and what to do with each result. The platforms run the
/// network and file work on a thread and feed the results back in here.
#[derive(Debug)]
pub struct Updater {
    pub status: Status,
    next_check: std::time::Instant,
}

impl Default for Updater {
    fn default() -> Self {
        Updater {
            status: Status::Idle,
            next_check: std::time::Instant::now() + FIRST_CHECK,
        }
    }
}

/// What the platform should do next.
#[derive(Debug, PartialEq)]
pub enum Next {
    Nothing,
    /// Check, using this source.
    Check(Source),
    /// Download, check and install this release.
    Install(Source, Box<Manifest>),
}

impl Updater {
    fn busy(&self) -> bool {
        matches!(self.status, Status::Checking | Status::Installing)
    }

    /// Called from the regular poll: starts a check when one is due.
    /// Called often; checks when one is due. `src` reads the settings and
    /// token, so it's only called then.
    pub fn poll(&mut self, src: impl FnOnce() -> Option<Source>) -> Next {
        let now = std::time::Instant::now();
        if now < self.next_check {
            return Next::Nothing;
        }
        self.next_check = now + CHECK_EVERY;
        self.check(src())
    }

    /// Check now (the Settings button, or a scheduled check).
    pub fn check(&mut self, src: Option<Source>) -> Next {
        if self.busy() {
            return Next::Nothing;
        }
        match src {
            None => {
                self.status = Status::Off;
                Next::Nothing
            }
            Some(s) => {
                self.status = Status::Checking;
                Next::Check(s)
            }
        }
    }

    /// The Settings button: install what was found, otherwise check.
    pub fn press(&mut self, src: Option<Source>) -> Next {
        match (std::mem::take(&mut self.status), src) {
            (Status::Available(m), Some(s)) => {
                self.status = Status::Installing;
                Next::Install(s, Box::new(m))
            }
            (other, src) => {
                self.status = other;
                self.check(src)
            }
        }
    }

    pub fn checked(
        &mut self,
        r: Result<Option<Manifest>, String>,
        auto: bool,
        src: Option<Source>,
    ) -> Next {
        match (r, src) {
            (Ok(None), _) => self.status = Status::UpToDate,
            (Ok(Some(m)), Some(s)) if auto => {
                self.status = Status::Installing;
                return Next::Install(s, Box::new(m));
            }
            (Ok(Some(m)), _) => self.status = Status::Available(m),
            (Err(e), _) => self.status = Status::Failed(e),
        }
        Next::Nothing
    }

    /// The install finished. On success the platform restarts Fader.
    pub fn installed<T>(&mut self, r: Result<T, String>) -> Option<T> {
        match r {
            Ok(t) => Some(t),
            Err(e) => {
                self.status = Status::Failed(e);
                None
            }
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
        let fetch = |g: &Request| -> Result<(u32, Vec<u8>), String> {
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

        let tampered = |g: &Request| -> Result<(u32, Vec<u8>), String> {
            if g.url.ends_with("/assets/2") || g.url.ends_with("/assets/3") {
                Ok((200, b"hellx".to_vec()))
            } else {
                fetch(g)
            }
        };
        assert!(download(&tampered, &src, &m).is_err());
        let denied = |_: &Request| -> Result<(u32, Vec<u8>), String> { Ok((404, Vec::new())) };
        assert!(check(&denied, &src, 0).unwrap_err().contains("token"));
    }

    #[test]
    fn updater_checks_on_schedule_and_installs_when_auto() {
        let src = || {
            Some(Source {
                repo: "a/b".into(),
                token: None,
            })
        };
        let mut u = Updater::default();
        assert_eq!(
            u.poll(src),
            Next::Nothing,
            "not before the first check is due"
        );
        assert!(matches!(u.check(src()), Next::Check(_)));
        assert_eq!(u.check(src()), Next::Nothing, "one check at a time");
        let m = Manifest::parse(MANIFEST).unwrap();
        assert!(matches!(
            u.checked(Ok(Some(m.clone())), true, src()),
            Next::Install(..)
        ));
        assert_eq!(u.status, Status::Installing);
        assert_eq!(u.installed::<()>(Err("disk full".into())), None);
        assert_eq!(u.status, Status::Failed("disk full".into()));

        let mut u = Updater::default();
        u.check(src());
        assert_eq!(u.checked(Ok(Some(m)), false, src()), Next::Nothing);
        assert!(
            matches!(u.press(src()), Next::Install(..)),
            "Update now installs"
        );
        let mut u = Updater::default();
        assert_eq!(u.check(None), Next::Nothing);
        assert_eq!(u.status, Status::Off);
    }

    #[test]
    fn redirects_drop_the_token_when_leaving_github() {
        let g = Source {
            repo: "a/b".into(),
            token: Some("tok".into()),
        }
        .asset_download(1);
        let same = follow(&g, "/repos/a/b/releases/assets/2").unwrap();
        assert!(same.url.starts_with("https://api.github.com/"));
        assert!(same.headers.iter().any(|(k, _)| k == "Authorization"));
        let away = follow(&g, "https://objects.githubusercontent.com/x?sig=1").unwrap();
        assert!(!away.headers.iter().any(|(k, _)| k == "Authorization"));
        assert!(away.headers.iter().any(|(k, _)| k == "Accept"));
        assert!(follow(&g, "http://evil.example/").is_err());
        assert!(follow(&g, "//evil.example/").is_err());
        assert!(follow(&g, "https://user@evil.example/").is_err());
    }

    #[test]
    fn token_files_are_read_carefully() {
        let d = std::env::temp_dir().join(format!("fader-token-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read_token(&d), None);
        std::fs::write(d.join("update-token.txt"), "\u{feff}github_pat_ABC_123\r\n").unwrap();
        assert_eq!(read_token(&d).as_deref(), Some("github_pat_ABC_123"));
        std::fs::write(d.join("update-token"), "abc\nX-Evil: 1").unwrap();
        assert_eq!(read_token(&d), None, "nothing that could add a header");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn redirects_are_followed_and_the_token_stays_with_github() {
        let g = Request {
            url: "https://api.github.com/a".into(),
            headers: vec![("Authorization".into(), "Bearer t".into())],
            form: None,
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let got = fetch_following(&g, |g| {
            seen.borrow_mut().push((g.url.clone(), g.headers.len()));
            Ok(match g.url.as_str() {
                "https://api.github.com/a" => Response {
                    status: 302,
                    body: Vec::new(),
                    location: Some("/b".into()),
                },
                "https://api.github.com/b" => Response {
                    status: 302,
                    body: Vec::new(),
                    location: Some("https://files.example.com/c".into()),
                },
                _ => Response {
                    status: 200,
                    body: b"ok".to_vec(),
                    location: None,
                },
            })
        });
        assert_eq!(got.unwrap(), (200, b"ok".to_vec()));
        assert_eq!(
            *seen.borrow(),
            vec![
                ("https://api.github.com/a".to_string(), 1),
                ("https://api.github.com/b".to_string(), 1),
                ("https://files.example.com/c".to_string(), 0),
            ]
        );
    }

    #[test]
    fn endless_redirects_give_up() {
        let g = Request {
            url: "https://api.github.com/a".into(),
            headers: Vec::new(),
            form: None,
        };
        let got = fetch_following(&g, |_| {
            Ok(Response {
                status: 301,
                body: Vec::new(),
                location: Some("/a".into()),
            })
        });
        assert!(got.unwrap_err().contains("Too many redirects"));
    }

    #[test]
    fn settings_page_says_where_updates_stand() {
        assert_eq!(Status::Idle.action(), Some("Check now"));
        assert_eq!(Status::Checking.action(), None);
        let m = Manifest::parse(MANIFEST).unwrap();
        assert_eq!(Status::Available(m).action(), Some("Update now"));
        assert!(version_text().starts_with("Fader "));
    }
}
