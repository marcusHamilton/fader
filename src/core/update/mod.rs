//! Updates: what a release looks like, whether it's newer, and checking a
//! download before it replaces Fader. The platform layers only fetch bytes
//! and swap the program file.
//!
//! Each new version on `main` becomes a release with a `latest.json` manifest
//! that lists each platform's file, its size and its SHA-256. Fader fetches
//! the manifest over HTTPS, and only installs a file whose size and hash
//! match.
//!
//! A release is newer when its version is higher. The manifest also carries
//! the CI build number, which copies from before version numbers compare, so
//! they keep updating too.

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

/// This copy's version, from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// "Fader 1.0.0", or "Fader 1.0.0 (local build)" for one made by hand.
pub fn version_text() -> String {
    match current_build() {
        0 => format!("Fader {VERSION} (local build)"),
        _ => format!("Fader {VERSION}"),
    }
}

/// A version number: major.minor.patch. A fix raises the last number, a new
/// feature the middle one, and a change that breaks something the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// "1.2.3", with an optional "v" in front. Anything else is None.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut next = || -> Option<u32> {
            let p = parts.next()?;
            let plain = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            (plain && (p == "0" || !p.starts_with('0'))).then(|| p.parse().ok())?
        };
        let v = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(v)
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

    /// Newer than the copy running `version`, built as `build`: a higher
    /// version, or the same one built later. A local build (0) takes any
    /// release.
    pub fn is_newer_than(&self, version: &str, build: u64) -> bool {
        if build == 0 {
            return true;
        }
        match (Version::parse(&self.version), Version::parse(version)) {
            (Some(theirs), Some(mine)) if theirs != mine => theirs > mine,
            _ => self.build > build,
        }
    }

    /// The release as people see it: "1.2.0".
    pub fn label(&self) -> String {
        self.version.clone()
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
pub fn check(
    fetch: Fetch,
    src: &Source,
    version: &str,
    build: u64,
) -> Result<Option<Manifest>, String> {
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
    Ok(m.is_newer_than(version, build).then(|| Manifest {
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
mod tests;
