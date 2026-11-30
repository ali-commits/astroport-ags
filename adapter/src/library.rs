//! The protocol 3 library entry: Astro Bot is always listed, and AGS says "Needs your game
//! dump" until the dump input is set and "Not built" until it has a build.
use crate::{dump::Detected, inputs, page::GAME_ID};
use serde_json::{json, Value};
use std::fs;

pub fn entry(detected: Detected) -> Value {
    let mut game = json!({
        "id": GAME_ID,
        "title": "Astro Bot",
        "platform": "PS5",
        "identity": {"scheme": "ps5-title", "value": GAME_ID},
        "installed": false,
        "inputs": inputs::specs(),
        "build": {"state": "missing"},
        "channels": [],
        "mods": false
    });
    let directory = match detected {
        Detected::Supported { dump, entry, .. } => {
            game["mods"] = json!(true);
            Some((dump, entry.version))
        }
        Detected::Unsupported { dump, version, .. } => Some((dump, version)),
        Detected::NotSet | Detected::NotFound => None,
    };
    if let Some((directory, version)) = directory {
        game["version"] = json!(version);
        // AGS owns the build and decides Built; this is the version a build would have.
        game["build"]["version"] = json!(version);
        let art = directory.join("sce_sys/icon0.png");
        if let Some(path) = art.to_str().filter(|_| {
            fs::symlink_metadata(&art)
                .is_ok_and(|meta| meta.is_file() && meta.len() <= 2 * 1024 * 1024)
        }) {
            game["cover"] = json!(path);
            game["icon"] = json!(path);
        }
    }
    game
}
