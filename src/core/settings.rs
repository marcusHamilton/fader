//! The settings file on disk: loading, reloading, saving edits made in the
//! window, and import and export. Both platforms use this, so the rules that
//! protect a user's file are written once:
//!
//! - an edit in the window never writes over a file that was edited by hand
//!   since it was loaded, or over a file that didn't load;
//! - an import replaces the file on purpose (that's how a broken file gets
//!   fixed), but can't change where updates come from, or startup;
//! - every save keeps the version before as `fader.backup.toml`;
//! - what's saved must read back the same;
//! - a file is written whole or not at all, so a crash can't leave half.

use crate::core::config::{Config, DEFAULT_CONFIG};
use crate::core::edit::{action_text, describe, import_settings, Edit};
use std::path::{Path, PathBuf};

pub struct SettingsFile {
    pub path: PathBuf,
    pub config: Config,
    /// The text as last loaded or saved; `None` if the file didn't load.
    pub loaded_text: Option<String>,
}

/// What a saved edit means for the window.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    /// A group to show, after adding one.
    pub shown: Option<usize>,
    /// Something worth saying, like a key that was taken from another job.
    pub notice: Option<String>,
}

pub const BACKUP_NAME: &str = "fader.backup.toml";

impl SettingsFile {
    /// Opens the file at `path`, writing the default first if there's none.
    /// A file with mistakes still opens, with an empty setup and the error.
    pub fn open(path: PathBuf) -> (SettingsFile, Option<String>) {
        if !path.exists() {
            let _ = write_whole(&path, DEFAULT_CONFIG);
        }
        let mut s = SettingsFile {
            path,
            config: Config::default(),
            loaded_text: None,
        };
        let err = s.reload().err();
        (s, err)
    }

    /// Reads the file again. On a mistake the settings in use stay as they
    /// were. Returns whether the dual output settings changed.
    pub fn reload(&mut self) -> Result<bool, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("Couldn't read {}: {e}", self.path.display()))?;
        let config = Config::parse(&text).map_err(|e| e.to_string())?;
        let mirror_changed = config.mirror != self.config.mirror;
        self.config = config;
        self.loaded_text = Some(text);
        Ok(mirror_changed)
    }

    fn backup(&self) {
        if self.path.exists() {
            let _ = std::fs::copy(&self.path, self.path.with_file_name(BACKUP_NAME));
        }
    }

    /// Writes `config` (with `text` as its file) and makes it the one in use.
    fn write(&mut self, config: Config, text: String) -> Result<(), String> {
        self.backup();
        write_whole(&self.path, &text).map_err(|e| format!("Couldn't save settings: {e}"))?;
        self.config = config;
        self.loaded_text = Some(text);
        Ok(())
    }

    /// Applies an edit from the window and saves it.
    pub fn save_edit(&mut self, e: Edit) -> Result<Saved, String> {
        let mut notice = None;
        if let Edit::SetKey(c, kind, Some(h)) = &e {
            if let Some(b) = self.config.bindings.iter().find(|b| b.hotkey == *h) {
                if self.config.key_for(*c, *kind) != Some(*h) {
                    notice = Some(format!(
                        "{h} was set to \"{}\"; it does this now.",
                        action_text(&b.actions, &self.config.groups)
                    ));
                }
            }
        }
        let mut next = self.config.clone();
        let shown = next.apply(e)?;
        let text = next.to_toml();
        if Config::parse(&text).is_err() {
            return Err("That change couldn't be saved.".into());
        }
        let on_disk = std::fs::read_to_string(&self.path).ok();
        match (&self.loaded_text, &on_disk) {
            (None, _) => {
                return Err("The settings file has a problem, so nothing was saved. Fix it, then reload the settings.".into())
            }
            (Some(t), Some(d)) if t != d => {
                return Err("The settings file was changed outside Fader. Reload the settings first so those changes aren't lost.".into())
            }
            _ => {}
        }
        self.write(next, text)?;
        Ok(Saved { shown, notice })
    }

    /// Uses the settings in `text` (an exported file). Where updates come
    /// from, and whether Fader starts at sign-in, stay as they are: a shared
    /// file must never be able to point Fader at someone else's releases.
    /// Returns a line saying what came in.
    pub fn import(&mut self, text: &str) -> Result<String, String> {
        let mut config = import_settings(text)?;
        config.updates = self.config.updates.clone();
        config.start_at_login = self.config.start_at_login;
        let said = describe(&config);
        let text = config.to_toml();
        self.write(config, text)?;
        Ok(said)
    }

    pub fn import_file(&mut self, file: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| format!("Couldn't read {}: {e}", file.display()))?;
        self.import(&text)
    }

    /// Writes the settings as they are (comments and all) to `file`.
    pub fn export(&self, file: &Path) -> Result<(), String> {
        let text = self
            .loaded_text
            .clone()
            .unwrap_or_else(|| self.config.to_toml());
        write_whole(file, &text).map_err(|e| format!("Couldn't save there: {e}"))
    }
}

/// Writes `bytes` to `path` so that the file is either the old one or the new
/// one, never half of each: it goes to a file beside it first, reaches the
/// disk, then takes the old one's place.
/// The first three lines of a settings problem, for a popup, with a count
/// of the rest (which the log has).
pub fn first_lines(s: &str) -> String {
    let lines: Vec<&str> = s.lines().take(3).collect();
    let more = s.lines().count().saturating_sub(3);
    if more > 0 {
        format!("{}\n…and {more} more (see the log)", lines.join("\n"))
    } else {
        lines.join("\n")
    }
}

pub fn write_whole(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    write_whole_with_mode(path, bytes, None)
}

/// Like write_whole, with the file's permissions on Linux: 0o600 for a
/// file only you may read, 0o755 for a program.
pub fn write_whole_with_mode(
    path: &Path,
    bytes: impl AsRef<[u8]>,
    #[cfg_attr(not(unix), allow(unused_variables))] mode: Option<u32>,
) -> std::io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".saving");
    let temp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    }
    let mut file = options.open(&temp)?;
    file.write_all(bytes.as_ref())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::edit::KeyKind;
    use crate::core::hotkey::Hotkey;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fader-settings-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("fader.toml")
    }

    #[test]
    fn a_new_file_gets_the_defaults_and_edits_keep_a_backup() {
        let path = temp("new");
        let _ = std::fs::remove_file(&path);
        let (mut s, err) = SettingsFile::open(path.clone());
        assert!(err.is_none());
        assert_eq!(s.config.groups.len(), 2);
        s.save_edit(Edit::SetPopup(false)).unwrap();
        assert!(!SettingsFile::open(path.clone()).0.config.osd);
        let backup = std::fs::read_to_string(path.with_file_name(BACKUP_NAME)).unwrap();
        assert_eq!(backup, DEFAULT_CONFIG);
    }

    #[test]
    fn never_writes_over_hand_edits_or_a_broken_file() {
        let path = temp("guard");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();
        let (mut s, _) = SettingsFile::open(path.clone());
        std::fs::write(&path, format!("{DEFAULT_CONFIG}\n# mine\n")).unwrap();
        assert!(s
            .save_edit(Edit::SetPopup(false))
            .unwrap_err()
            .contains("outside Fader"));
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));

        std::fs::write(&path, "this isn't toml = = =").unwrap();
        let (mut s, err) = SettingsFile::open(path.clone());
        assert!(err.is_some());
        assert!(s.save_edit(Edit::AddGroup).unwrap_err().contains("problem"));
        assert!(s.reload().is_err(), "a bad file keeps the settings in use");
    }

    #[test]
    fn taking_a_key_says_what_it_did_before() {
        let path = temp("key");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();
        let (mut s, _) = SettingsFile::open(path);
        let f8 = Hotkey::parse("F8").unwrap();
        let saved = s
            .save_edit(Edit::SetKey(1, KeyKind::Louder, Some(f8)))
            .unwrap();
        assert!(saved.notice.unwrap().contains("up Everything"));
    }

    #[test]
    fn an_import_cannot_change_where_updates_come_from() {
        let path = temp("import");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();
        let (mut s, _) = SettingsFile::open(path.clone());
        // Windows checkouts can have CRLF line endings.
        let default = DEFAULT_CONFIG.replace("\r\n", "\n");
        assert!(default.contains("[updates]\nauto = true\n"));
        let shared = format!(
            "{}\n[updates]\nauto = true\nrepo = \"someone-else/fader\"\n",
            default.replace("[updates]\nauto = true\n", "")
        )
        .replace("start_at_login = false", "start_at_login = true");
        let said = s.import(&shared).unwrap();
        assert!(said.starts_with("Imported"));
        assert_eq!(s.config.updates.repo, "");
        assert!(!s.config.start_at_login);
        let back = SettingsFile::open(path).0;
        assert_eq!(back.config.updates.repo, "");
    }

    #[test]
    fn export_writes_the_file_as_it_is() {
        let path = temp("export");
        std::fs::write(&path, DEFAULT_CONFIG).unwrap();
        let (s, _) = SettingsFile::open(path.clone());
        let out = path.with_file_name("out.toml");
        s.export(&out).unwrap();
        assert_eq!(std::fs::read_to_string(out).unwrap(), DEFAULT_CONFIG);
    }

    #[cfg(unix)]
    #[test]
    fn a_whole_write_can_set_the_file_s_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp("mode.bin");
        write_whole_with_mode(&path, b"x", Some(0o600)).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
        let _ = std::fs::remove_file(&path);
    }
}
