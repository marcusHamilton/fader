//! Checking for, fetching and checking updates.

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
    assert_eq!(m.label(), "0.1.0");
    assert_eq!(m.asset().unwrap().platform, PLATFORM);
    assert!(m.is_newer_than("0.1.0", 13));
    assert!(!m.is_newer_than("0.1.0", 14));
    assert!(
        m.is_newer_than("0.1.0", 0),
        "a local build takes any release"
    );
}

#[test]
fn a_higher_version_is_newer_whatever_its_build() {
    let m = |version: &str, build: u64| Manifest {
        version: version.into(),
        build,
        ..Manifest::parse(MANIFEST).unwrap()
    };
    // From the build-numbered releases to the first numbered one.
    assert!(m("1.0.0", 63).is_newer_than("0.1.0", 61));
    assert!(m("1.0.1", 64).is_newer_than("1.0.0", 63));
    assert!(
        m("1.10.0", 90).is_newer_than("1.9.4", 80),
        "numbers, not text"
    );
    assert!(
        !m("1.0.0", 63).is_newer_than("1.0.1", 64),
        "never back down"
    );
    assert!(
        !m("1.0.0", 99).is_newer_than("1.1.0", 70),
        "a re-run of an old release isn't newer"
    );
    assert!(!m("1.0.0", 63).is_newer_than("1.0.0", 63));
    assert!(
        m("1.0.0", 64).is_newer_than("1.0.0", 63),
        "the same version built again"
    );
    assert!(
        m("odd", 70).is_newer_than("1.0.0", 63),
        "else builds decide"
    );
}

#[test]
fn versions_read_as_three_numbers() {
    assert_eq!(Version::parse("1.2.3"), Some(Version(1, 2, 3)));
    assert_eq!(Version::parse("v10.0.12"), Some(Version(10, 0, 12)));
    assert!(Version(1, 10, 0) > Version(1, 9, 9));
    for bad in [
        "",
        "1.2",
        "1.2.3.4",
        "1.02.3",
        "1.x.3",
        "-1.2.3",
        "1.2.3-beta",
        "1..3",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad}");
    }
    assert!(
        Version::parse(VERSION).is_some(),
        "Cargo.toml has a plain version"
    );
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
        check(&fetch, &src, "0.1.0", 14).unwrap().is_none(),
        "same build: nothing to do"
    );
    let m = check(&fetch, &src, "0.1.0", 3).unwrap().expect("newer");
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
    assert!(check(&denied, &src, "0.1.0", 0)
        .unwrap_err()
        .contains("token"));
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
