//! Signing in to Discord through your own Discord app: the approval's code
//! is traded for a token with PKCE, so no client secret is needed, and the
//! token is kept in a private file beside the settings.

use super::LinkSettings;
use crate::core::update::Request;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The scopes Fader asks for: reading your voice channel and setting
/// someone's volume in it.
pub const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
/// The file the sign-in is kept in, beside the settings.
pub const TOKEN_FILE: &str = "discord-token";
/// An optional file holding your app's client secret, for an app that isn't
/// set up as a public client. Read only by Fader, never written.
pub const SECRET_FILE: &str = "discord-secret";

/// The sign-in Discord gave Fader, as kept in the token file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// Seconds since 1970 when `access` stops working.
    pub expires_at: u64,
}

impl Tokens {
    /// Discord's answer from its token address.
    pub fn from_answer(body: &[u8], now: u64) -> Result<Tokens, String> {
        let v: Value = serde_json::from_slice(body)
            .map_err(|_| "Discord's sign-in answer wasn't readable".to_string())?;
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Ok(Tokens {
            access: text("access_token").ok_or("Discord's answer had no token")?,
            refresh: text("refresh_token").unwrap_or_default(),
            expires_at: now + v.get("expires_in").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    /// Worn out within the next minute.
    pub fn expired(&self, now: u64) -> bool {
        now + 60 >= self.expires_at
    }
}

/// A code verifier and its challenge for signing in without a client secret
/// (PKCE, RFC 7636): Discord gets the challenge, and only whoever holds the
/// verifier can turn the approval into a token.
pub fn pkce() -> (String, String) {
    let verifier = base64url(&random_bytes());
    let challenge = base64url(&sha2_256(verifier.as_bytes()));
    (verifier, challenge)
}

fn sha2_256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

/// 32 bytes no one can guess: std's hash keys come from the system's
/// random source, and every RandomState gets new ones.
fn random_bytes() -> [u8; 32] {
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let mut out = [0u8; 32];
    for (i, chunk) in out.chunks_mut(8).enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_usize(i);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    out
}

/// Base64 for addresses (RFC 4648 §5), without `=` padding.
pub fn base64url(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// A form body (`a=1&b=two%20words`).
pub fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", url_escape(k), url_escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn url_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The request that trades an approval or an old sign-in for a token.
/// `grant` holds the grant's own fields.
pub fn token_request(
    settings: &LinkSettings,
    secret: Option<&str>,
    grant: &[(&str, &str)],
) -> Request {
    let mut fields = vec![("client_id", settings.client_id.as_str())];
    fields.extend_from_slice(grant);
    if let Some(secret) = secret {
        fields.push(("client_secret", secret));
    }
    Request {
        url: TOKEN_URL.into(),
        headers: vec![
            ("Accept".into(), "application/json".into()),
            ("User-Agent".into(), "Fader".into()),
        ],
        form: Some(form(&fields)),
    }
}

/// Turns a token answer into a sign-in, or says in plain words why not.
pub(super) fn tokens_from(answer: Result<(u32, Vec<u8>), String>) -> Result<Tokens, String> {
    let (status, body) = answer?;
    if status == 200 {
        return Tokens::from_answer(&body, now_secs());
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let error = v.get("error").and_then(Value::as_str).unwrap_or("");
    let detail = v
        .get("error_description")
        .and_then(Value::as_str)
        .unwrap_or(error);
    Err(match error {
        "invalid_client" => "Discord wants a client secret. Turn on Public Client in your app's OAuth2 page in the Developer Portal.".into(),
        _ if detail.contains("redirect") => "Discord didn't accept the redirect. Add http://localhost under Redirects in your app's OAuth2 page.".into(),
        _ => format!("Discord didn't accept the sign-in ({status}: {detail})."),
    })
}

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// Reads your app's client secret, if you put one in `discord-secret`.
pub fn read_secret(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(SECRET_FILE)).ok()?;
    let s = text.trim_start_matches('\u{feff}').trim();
    let ok = !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_graphic());
    ok.then(|| s.to_string())
}

pub(super) fn load_tokens(dir: &Path) -> Option<Tokens> {
    serde_json::from_slice(&std::fs::read(dir.join(TOKEN_FILE)).ok()?).ok()
}

/// Keeps the sign-in where only you can read it.
pub(super) fn save_tokens(dir: &Path, tokens: &Tokens) -> io::Result<()> {
    let text = serde_json::to_vec(tokens).map_err(io::Error::other)?;
    write_private(&dir.join(TOKEN_FILE), &text)
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn base64url_matches_the_rfc() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn pkce_challenge_is_the_rfc_example() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64url(&sha2_256(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (v1, c1) = pkce();
        let (v2, _) = pkce();
        assert_eq!(v1.len(), 43);
        assert_ne!(v1, v2);
        assert_eq!(c1, base64url(&sha2_256(v1.as_bytes())));
    }

    #[test]
    fn forms_are_escaped() {
        assert_eq!(
            form(&[("a", "1 2"), ("redirect_uri", "http://localhost")]),
            "a=1%202&redirect_uri=http%3A%2F%2Flocalhost"
        );
    }

    fn settings() -> LinkSettings {
        LinkSettings {
            client_id: "123".into(),
            built_in: false,
            redirect: "http://localhost".into(),
            dir: PathBuf::new(),
        }
    }

    #[test]
    fn the_token_request_carries_the_secret_only_when_there_is_one() {
        let r = token_request(&settings(), None, &[("grant_type", "refresh_token")]);
        assert_eq!(r.url, TOKEN_URL);
        assert_eq!(
            r.form.as_deref(),
            Some("client_id=123&grant_type=refresh_token")
        );
        let r = token_request(&settings(), Some("s"), &[]);
        assert_eq!(r.form.as_deref(), Some("client_id=123&client_secret=s"));
    }

    #[test]
    fn token_answers_read_and_explain() {
        let t = Tokens::from_answer(
            br#"{"access_token":"a","refresh_token":"r","expires_in":604800}"#,
            1000,
        );
        assert_eq!(
            t,
            Ok(Tokens {
                access: "a".into(),
                refresh: "r".into(),
                expires_at: 605_800
            })
        );
        let tokens = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 1000,
        };
        assert!(tokens.expired(950));
        assert!(!tokens.expired(900));
        let refused = tokens_from(Ok((401, br#"{"error":"invalid_client"}"#.to_vec())));
        assert!(refused.is_err_and(|e| e.contains("Public Client")));
        let bad = tokens_from(Ok((
            400,
            br#"{"error":"invalid_request","error_description":"Invalid \"redirect_uri\" in request."}"#.to_vec(),
        )));
        assert!(bad.is_err_and(|e| e.contains("http://localhost")));
    }

    #[test]
    fn the_secret_file_is_read_and_checked() {
        let dir = std::env::temp_dir().join(format!("fader-discord-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(read_secret(&dir), None);
        let _ = std::fs::write(dir.join(SECRET_FILE), "\u{feff} abc123 \n");
        assert_eq!(read_secret(&dir).as_deref(), Some("abc123"));
        let tokens = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 5,
        };
        assert!(save_tokens(&dir, &tokens).is_ok());
        assert_eq!(load_tokens(&dir), Some(tokens));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(TOKEN_FILE)).map(|m| m.permissions().mode());
            assert_eq!(mode.map(|m| m & 0o777).ok(), Some(0o600));
        }
        let _ = std::fs::remove_file(dir.join(SECRET_FILE));
        let _ = std::fs::remove_file(dir.join(TOKEN_FILE));
        let _ = std::fs::remove_dir(&dir);
    }
}
