//! The protocol 3 library entry: Astro Bot is always listed, and AGS says "Needs your game
//! dump" until the dump input is set and "Not built" until it has a build.
use crate::{dump::Detected, inputs, page::GAME_ID};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

pub fn entry(detected: Detected, data: &Path) -> Value {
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
        if let Some(path) = art_copy(&directory.join("sce_sys/icon0.png"), data) {
            game["cover"] = json!(path);
            game["icon"] = json!(path);
        }
    }
    game
}

/// AGS takes art only from the extension's own folders and the dump is a game input, so the
/// dump's icon is copied into the data folder. Returns the absolute path of the copy.
fn art_copy(source: &Path, data: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(source).ok()?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(source).ok()?;
    let folder = data.join("art");
    fs::create_dir_all(&folder).ok()?;
    let target: PathBuf = folder.join("icon0.png");
    if fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
        let partial = folder.join("icon0.png.partial");
        fs::write(&partial, &bytes).ok()?;
        fs::rename(&partial, &target).ok()?;
    }
    target.canonicalize().ok()?.to_str().map(str::to_owned)
}
