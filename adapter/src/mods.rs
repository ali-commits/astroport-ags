//! Protocol 3 mods: the advanced patches the dump's patch file offers. AGS keeps them in the
//! game's profiles and sends the active profile's choice with every launch.
use crate::settings::SettingsMap;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// `mods.list` for a dump of `version` whose patch file offers `available`.
pub fn list(map: &SettingsMap, available: &BTreeSet<String>, version: &str) -> Value {
    map.advanced
        .iter()
        .filter(|entry| available.contains(&entry.id))
        .map(|entry| {
            json!({"id": entry.id, "title": entry.label, "version": version,
                "source": "AstroPort", "default_on": entry.default})
        })
        .collect()
}

/// The mods the launch's profile turns on; `None` without a profile (the defaults apply).
pub fn chosen(profile: &Value) -> Option<BTreeSet<String>> {
    let mods = profile["mods"].as_array()?;
    Some(
        mods.iter()
            .filter(|choice| choice["on"] == true)
            .filter_map(|choice| choice["id"].as_str().map(str::to_owned))
            .collect(),
    )
}
