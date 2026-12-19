//! Picking an output device from a short name in the config, like "Speakers"
//! or "Arctis", against the full names the system uses.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

/// `default` means the system's current default output. Otherwise an exact name wins,
/// then the first name that contains the text, ignoring case.
pub fn pick_device<'a>(
    devices: &'a [DeviceInfo],
    wanted: &str,
    default_id: Option<&str>,
) -> Option<&'a DeviceInfo> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    if wanted.eq_ignore_ascii_case("default") {
        return default_id.and_then(|id| devices.iter().find(|d| d.id == id));
    }
    let w = wanted.to_lowercase();
    devices
        .iter()
        .find(|d| d.name.to_lowercase() == w)
        .or_else(|| devices.iter().find(|d| d.name.to_lowercase().contains(&w)))
}

/// The next device in a cycle list after the current default, wrapping round.
pub fn next_in_cycle<'a>(
    devices: &'a [DeviceInfo],
    cycle: &[String],
    default_id: Option<&str>,
) -> Option<&'a DeviceInfo> {
    let mut resolved: Vec<&DeviceInfo> = Vec::new();
    for d in cycle.iter().filter_map(|c| pick_device(devices, c, None)) {
        // Two names for the same device would leave "next" stuck on it.
        if !resolved.iter().any(|r| r.id == d.id) {
            resolved.push(d);
        }
    }
    if resolved.is_empty() {
        return None;
    }
    let pos = default_id.and_then(|id| resolved.iter().position(|d| d.id == id));
    Some(match pos {
        Some(i) => resolved[(i + 1) % resolved.len()],
        None => resolved[0],
    })
}

/// The device id form that Windows' per-app output setting takes.
pub fn per_app_device_id(endpoint_id: &str) -> String {
    format!(r"\\?\SWD#MMDEVAPI#{endpoint_id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_skips_names_for_the_same_device() {
        let d = devs();
        let cycle = vec![
            "Speakers".to_string(),
            "speak".to_string(),
            d[0].name.clone(),
        ];
        let first = next_in_cycle(&d, &cycle, None).unwrap().id.clone();
        let second = next_in_cycle(&d, &cycle, Some(&first)).unwrap().id.clone();
        assert_ne!(first, second);
    }

    fn devs() -> Vec<DeviceInfo> {
        vec![
            DeviceInfo {
                id: "a".into(),
                name: "Headphones (Arctis Nova Pro)".into(),
            },
            DeviceInfo {
                id: "b".into(),
                name: "Speakers (Realtek(R) Audio)".into(),
            },
            DeviceInfo {
                id: "c".into(),
                name: "Speakers".into(),
            },
        ]
    }

    #[test]
    fn picks_by_default_exact_and_part() {
        let d = devs();
        assert_eq!(pick_device(&d, "default", Some("b")).unwrap().id, "b");
        assert_eq!(pick_device(&d, "DEFAULT", None), None);
        assert_eq!(
            pick_device(&d, "speakers", None).unwrap().id,
            "c",
            "exact name beats a partial one"
        );
        assert_eq!(pick_device(&d, "realtek", None).unwrap().id, "b");
        assert_eq!(pick_device(&d, "arctis", None).unwrap().id, "a");
        assert_eq!(pick_device(&d, "Bluetooth", None), None);
        assert_eq!(pick_device(&d, "  ", None), None);
    }

    #[test]
    fn cycles_outputs() {
        let d = devs();
        let cycle = vec![
            "Arctis".to_string(),
            "Realtek".to_string(),
            "Missing".to_string(),
        ];
        assert_eq!(next_in_cycle(&d, &cycle, Some("a")).unwrap().id, "b");
        assert_eq!(next_in_cycle(&d, &cycle, Some("b")).unwrap().id, "a");
        assert_eq!(
            next_in_cycle(&d, &cycle, Some("c")).unwrap().id,
            "a",
            "not in the list starts at the top"
        );
        assert_eq!(next_in_cycle(&d, &[], Some("a")), None);
    }

    #[test]
    fn per_app_id_format() {
        assert_eq!(
            per_app_device_id("{0.0.0.00000000}.{1234}"),
            r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{1234}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
        );
    }
}
