//! Protocol 3 inputs: the game dump is the one thing the owner supplies. AGS keeps its path and
//! sends it with every job and launch; the adapter keeps a copy to list the game's version.
use crate::dump::Detected;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const DUMP: &str = "dump";

/// The `inputs` of the library entry. AGS shows "Needs your game dump" until it is set.
pub fn specs() -> Value {
    json!([{"id": DUMP, "label": "your game dump", "kind": "folder"}])
}

/// The dump path in an `inputs` map, when it is absolute.
pub fn dump(inputs: &Value) -> Option<PathBuf> {
    inputs[DUMP]
        .as_str()
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The `inputs.check` path, refused unless it is the dump input and absolute.
pub fn check_params(params: &Value) -> Result<&Path, &'static str> {
    if params["id"] != DUMP {
        return Err("AstroPort has no such input.");
    }
    params["path"]
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .ok_or("Choose a full path.")
}

/// The `inputs.check` reply for what the folder holds.
pub fn state(detected: &Detected) -> Value {
    match detected {
        Detected::Supported { entry, .. } => {
            json!({"id": DUMP, "state": "ok", "version": entry.version})
        }
        Detected::Unsupported {
            version, message, ..
        } => json!({"id": DUMP, "state": "unsupported", "message": message, "version": version}),
        Detected::NotSet | Detected::NotFound => {
            json!({"id": DUMP, "state": "missing", "message": "No Astro Bot dump in this folder."})
        }
    }
}
