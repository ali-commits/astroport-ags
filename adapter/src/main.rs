mod device;
mod dump;
mod inputs;
mod launch;
mod library;
mod mods;
mod page;
mod rpc;
mod settings;
mod sheet;
mod values;

use device::Device;
use dump::{Detected, HashCache, Versions};
use page::GAME_ID;
use rpc::{read_frame, write_frame, RpcError};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};
use values::Store;

const DAMAGED_INSTALLATION: &str = "The AstroPort installation is damaged. Repair it.";

struct State {
    install: PathBuf,
    data: PathBuf,
    release: Option<String>,
    versions: Versions,
    map: Result<settings::SettingsMap, String>,
    store: Store,
    cache: HashCache,
    /// The facts AGS sent with `hello`; a job or launch may send newer ones.
    device: Device,
    events: Vec<Value>,
}

fn not_found_game() -> RpcError {
    RpcError::new("not-found", "AstroPort has no such game.")
}

fn absolute(value: &Value) -> Option<&Path> {
    value.as_str().map(Path::new).filter(|p| p.is_absolute())
}

impl State {
    /// The dump AGS sent in `inputs`, else the one last checked.
    fn detect(&mut self, inputs: &Value) -> Detected {
        let dump = inputs::dump(inputs).or_else(|| self.store.dump_folder());
        dump::detect(dump.as_deref(), &self.versions, &mut self.cache)
    }

    fn build_state(&self, dir: Option<&Path>, version: &str, eboot_sha256: &str) -> &'static str {
        match self.release.as_deref() {
            Some(release) => dump::build_state(dir, version, eboot_sha256, release),
            None => "missing",
        }
    }

    fn device_for(&self, facts: &Value) -> Device {
        if facts.is_object() {
            Device::from_facts(facts)
        } else {
            self.device.clone()
        }
    }

    fn map(&self) -> Result<&settings::SettingsMap, RpcError> {
        self.map
            .as_ref()
            .map_err(|_| RpcError::new("failed", DAMAGED_INSTALLATION))
    }

    fn available(&self, entry: &dump::VersionEntry) -> Result<BTreeSet<String>, RpcError> {
        self.map()?
            .available(&self.install.join("patches").join(&entry.patches))
            .map_err(|_| RpcError::new("failed", DAMAGED_INSTALLATION))
    }

    fn game_page(&mut self, params: &Value) -> Result<Value, RpcError> {
        let detected = self.detect(&params["inputs"]);
        let defaults = device::defaults(&self.device);
        let (build, available) = match &detected {
            Detected::Supported {
                entry,
                eboot_sha256,
                ..
            } => (
                self.build_state(absolute(&params["build_dir"]), &entry.version, eboot_sha256),
                self.available(entry)?,
            ),
            _ => ("missing", Default::default()),
        };
        Ok(page::game_page(
            &detected,
            build,
            self.map()?,
            &available,
            &defaults,
        ))
    }

    fn supported_dump(
        &mut self,
        inputs: &Value,
    ) -> Result<(PathBuf, dump::VersionEntry, String), RpcError> {
        let failed = |message: &str| RpcError::new("failed", message);
        match self.detect(inputs) {
            Detected::Supported {
                dump,
                entry,
                eboot_sha256,
            } => Ok((dump, entry, eboot_sha256)),
            Detected::Unsupported { message, .. } => Err(failed(&message)),
            Detected::NotSet => Err(failed("Choose the folder of your Astro Bot dump.")),
            Detected::NotFound => Err(failed("No Astro Bot dump in this folder.")),
        }
    }

    /// Protocol 3 jobs: `params.params` holds the typed parameters (action, location, inputs).
    fn job_plan(&mut self, params: &Value) -> Result<Value, RpcError> {
        if params["game"] != GAME_ID {
            return Err(not_found_game());
        }
        let typed = &params["params"];
        let action = typed["action"].as_str().or(params["job"].as_str());
        match action {
            Some("build" | "rebuild") => {
                let out = absolute(&typed["location"]).ok_or_else(|| {
                    RpcError::new("invalid-params", "AGS gave no folder for the build.")
                })?;
                let (dump, _, _) = self.supported_dump(&typed["inputs"])?;
                let device = self.device_for(&typed["device"]);
                Ok(sheet::job_plan(
                    &self.install,
                    &self.data,
                    &dump,
                    out,
                    &device.cpu_vendor,
                    action == Some("rebuild"),
                ))
            }
            Some("clean") => Ok(sheet::clean_plan(&self.install, &self.data)),
            _ => Err(RpcError::new("not-found", "AstroPort has no such job.")),
        }
    }

    fn launch_plan(&mut self, params: &Value) -> Result<Value, RpcError> {
        if params["game"] != GAME_ID {
            return Err(not_found_game());
        }
        let (_, entry, eboot_sha256) = self.supported_dump(&params["inputs"])?;
        let failed = |message: &str| RpcError::new("failed", message);
        let run = absolute(&params["build_dir"])
            .filter(|dir| self.build_state(Some(dir), &entry.version, &eboot_sha256) != "missing")
            .ok_or_else(|| failed("Build the game files first."))?;
        let device = self.device_for(&params["device"]);
        let defaults = device::defaults(&device);
        let available = self.available(&entry)?;
        let map = self.map()?;
        let launch = launch::Launch {
            install: &self.install,
            data: &self.data,
            run,
            mods: mods::chosen(&params["profile"]),
            entry: &entry,
            map,
            available: &available,
            defaults: page::item_defaults(map, &available, &defaults),
            screen: device.screen,
            nvidia: defaults.dlss,
        };
        launch::plan(&launch, params).map_err(|message| failed(&message))
    }

    fn inputs_check(&mut self, params: &Value) -> Result<Value, RpcError> {
        if params["game"] != GAME_ID {
            return Err(not_found_game());
        }
        let path = inputs::check_params(params)
            .map_err(|message| RpcError::new("invalid-params", message))?
            .to_owned();
        let detected = dump::detect(Some(&path), &self.versions, &mut self.cache);
        let state = inputs::state(&detected);
        if state["state"] != "missing" {
            // Kept to list the game's version and art; AGS sends its own copy with every job.
            let values = [("dump_folder".to_owned(), json!(path))].into();
            self.store
                .set_machine(values)
                .map_err(|message| RpcError::new("failed", message))?;
        }
        Ok(state)
    }

    fn mods_list(&mut self, params: &Value) -> Result<Value, RpcError> {
        if params["game"] != GAME_ID {
            return Err(not_found_game());
        }
        match self.detect(&Value::Null) {
            Detected::Supported { entry, .. } => {
                let available = self.available(&entry)?;
                Ok(mods::list(self.map()?, &available, &entry.version))
            }
            _ => Ok(json!([])),
        }
    }

    fn library_list(&mut self) -> Value {
        let detected = self.detect(&Value::Null);
        json!({"games": [library::entry(detected)]})
    }
}

fn dispatch(state: &mut State, method: &str, params: &Value) -> Result<Value, RpcError> {
    if method != "hello" && state.map.is_err() {
        return Err(RpcError::new("failed", DAMAGED_INSTALLATION));
    }
    match method {
        "hello" => {
            if params["device"].is_object() {
                state.device = Device::from_facts(&params["device"]);
            }
            Ok(json!({
                "protocol": 3,
                // AGS requires the installed manifest's version here (it refuses a mismatch at install).
                "version": state.release.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")),
                "roles": ["launcher"],
                "features": ["library", "page", "values", "jobs", "live", "native_frames", "metrics"],
                "controllers": [{
                    "kind": "dualsense",
                    "features": ["gyro", "touchpad", "adaptive_triggers", "haptics"]
                }],
                "metrics": [
                    {"key": "game_fps", "label": "Game FPS", "unit": "fps", "type": "number", "min_interval_ms": 1000},
                    {"key": "frame_time_ms", "label": "Frame time", "unit": "ms", "type": "number", "min_interval_ms": 1000}
                ]
            }))
        }
        "library.list" => Ok(state.library_list()),
        "launch.plan" => state.launch_plan(params),
        "job.plan" => state.job_plan(params),
        "inputs.check" => state.inputs_check(params),
        "mods.list" => state.mods_list(params),
        // AGS reads library.list after this notice; nothing here depends on it.
        "job.finished" => Ok(json!({})),
        "values.get" => match params["scope"].as_str() {
            Some("machine") => Ok(json!({"values": state.store.machine()})),
            Some("game") => Ok(json!({"values": {}})),
            _ => Err(RpcError::new(
                "invalid-params",
                "Choose a valid value scope.",
            )),
        },
        "values.set" => {
            match params["scope"].as_str() {
                Some("machine") => {}
                Some("game") => {
                    return Err(RpcError::new(
                        "invalid-params",
                        "AstroPort has no per-game values.",
                    ));
                }
                _ => {
                    return Err(RpcError::new(
                        "invalid-params",
                        "Choose a valid value scope.",
                    ))
                }
            }
            let values = serde_json::from_value(params["values"].clone()).map_err(|_| {
                RpcError::new("invalid-params", "Provide machine values as an object.")
            })?;
            state.store.set_machine(values).map_err(|message| {
                let code = if message == values::SAVE_ERROR {
                    "failed"
                } else {
                    "invalid-params"
                };
                RpcError::new(code, message)
            })?;
            state
                .events
                .push(json!({"method": "library.changed", "params": {}}));
            state
                .events
                .push(json!({"method": "page.changed", "params": {}}));
            Ok(json!({"values": state.store.machine()}))
        }
        "page.describe" => {
            let page = if params["game"].is_null() {
                let detected = state.detect(&Value::Null);
                page::extension_page(&detected)
            } else if params["game"] != GAME_ID {
                return Err(not_found_game());
            } else {
                state.game_page(params)?
            };
            if cfg!(debug_assertions) {
                let limits = page::check_limits(&page);
                debug_assert!(limits.is_ok(), "{limits:?}");
            }
            Ok(page)
        }
        _ => Err(RpcError::new(
            "unknown-method",
            format!("AstroPort does not know {method}."),
        )),
    }
}

fn installed_release(install: &Path) -> Option<String> {
    let manifest = fs::read_to_string(install.join("ags-extension.toml")).ok()?;
    // Match the runner's parser for the release written to build.json.
    manifest
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "version")
        .and_then(|(_, value)| value.trim_start().strip_prefix('"'))
        .and_then(|value| value.split_once('"'))
        .map(|(version, _)| version.to_owned())
}

fn run() -> io::Result<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let executable = env::current_exe()?;
    let install = executable
        .parent()
        .and_then(|bin| bin.parent())
        .ok_or_else(|| io::Error::other("Cannot find the AstroPort install folder."))?
        .to_owned();
    let data = env::current_dir()?;
    let versions =
        dump::load_versions(&install.join("patches/versions.json")).map_err(io::Error::other)?;
    let map = settings::load(&install.join("patches/settings.json"));
    let store = Store::load(&data);
    let mut state = State {
        release: installed_release(&install),
        install,
        data,
        versions,
        map,
        store,
        cache: HashCache::default(),
        device: Device::default(),
        events: Vec::new(),
    };

    while let Some(request) = read_frame(&mut stdin)? {
        let id = &request["id"];
        let result = match request["method"].as_str() {
            Some(method) => dispatch(&mut state, method, &request["params"]),
            None => Err(RpcError::new(
                "invalid-params",
                "An adapter method is required.",
            )),
        };
        let reply = match result {
            Ok(result) => json!({"id": id, "result": result}),
            Err(e) => json!({"id": id, "error": {"code": e.code, "message": e.message}}),
        };
        write_frame(&mut stdout, &reply)?;
        for event in state.events.drain(..) {
            write_frame(&mut stdout, &event)?;
        }
    }

    Ok(())
}

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("astroport-adapter: {error}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
