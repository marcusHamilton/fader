//! Short words and numbers shown in the window.

pub(super) fn pct(level: f32) -> String {
    format!("{}%", (level * 100.0).round() as i32)
}

/// "Chrome, Spotify +2" from a list of app names.
pub fn summarize_apps(names: &[String]) -> String {
    if names.is_empty() {
        return "Nothing playing".into();
    }
    let shown: Vec<&str> = names.iter().take(2).map(String::as_str).collect();
    let more = names.len().saturating_sub(2);
    if more > 0 {
        format!("{} +{more}", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// `discord` -> `Discord`, `valorant-win64-shipping` -> `Valorant`.
pub fn pretty_app(exe: &str) -> String {
    // Someone in Discord keeps their whole name: "Jockie Music (Discord)".
    if let Some(name) = crate::core::mixer::discord_user(exe) {
        return format!("{} (Discord)", capitalized(name));
    }
    let base = exe.split(['-', '_']).next().unwrap_or(exe);
    capitalized(if base.is_empty() { exe } else { base })
}

fn capitalized(word: &str) -> String {
    let mut c = word.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}
