//! Protocol 3: the dump is an input, AGS gives the build folder, mods, and device facts.
#[allow(dead_code)]
mod common;

use common::{Adapter, Fixture};
use serde_json::{json, Value};
use std::fs;

fn facts(vendor: &str, vram_mib: u64, cpu: &str) -> Value {
    json!({
        "gpu_vendor": vendor, "gpu_name": "", "vram_mib": vram_mib, "cpu_vendor": cpu,
        "cpu_level": "x86_64_v3", "os": "Linux", "screen": [3840, 2160]
    })
}

fn hello(a: &mut Adapter, device: Value) -> Value {
    a.call(
        "hello",
        json!({"protocol": 3, "ags": "0.42.0", "features": [], "device": device,
            "roles_known": ["emulator", "launcher", "store"]}),
    )
}

fn check_dump(a: &mut Adapter, f: &Fixture) -> Value {
    a.call(
        "inputs.check",
        json!({"game": "PPSA21567", "id": "dump", "path": f.dump}),
    )
}

fn job_plan(a: &mut Adapter, action: &str, params: Value) -> Value {
    a.call(
        "job.plan",
        json!({"job": action, "game": "PPSA21567", "params": params, "cleanup": false, "resume": null}),
    )
}

#[test]
fn hello_answers_protocol_3_launcher() {
    let f = Fixture::new();
    let mut a = Adapter::spawn(&f);
    let r = hello(&mut a, facts("nvidia", 24576, "AuthenticAMD"));
    assert_eq!(r["result"]["protocol"], 3, "{r}");
    assert_eq!(r["result"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(r["result"]["roles"], json!(["launcher"]));
    assert_eq!(
        r["result"]["features"],
        json!(["library", "page", "values", "jobs", "live", "metrics"])
    );
    // The notice after a job is answered, not refused.
    let done = a.call(
        "job.finished",
        json!({"job": "build", "game": "PPSA21567", "outcome": "completed"}),
    );
    assert_eq!(done["result"], json!({}), "{done}");
}

#[test]
fn the_game_is_listed_as_needs_input_without_a_dump() {
    let f = Fixture::new();
    let mut a = Adapter::spawn(&f);
    let games = a.call("library.list", json!({}))["result"]["games"].clone();
    assert_eq!(
        games,
        json!([{
            "id": "PPSA21567",
            "title": "Astro Bot",
            "platform": "PS5",
            "identity": {"scheme": "ps5-title", "value": "PPSA21567"},
            "installed": false,
            "inputs": [{"id": "dump", "label": "your game dump", "kind": "folder"}],
            "build": {"state": "missing"},
            "channels": [],
            "mods": false
        }])
    );
    // The game page has nothing of its own yet: AGS asks for the dump on it.
    let page = a.call("page.describe", json!({"game": "PPSA21567"}));
    assert_eq!(page["result"]["sections"], json!([]), "{page}");

    // A folder without a dump is missing and not kept.
    let empty = tempfile::tempdir().unwrap();
    let r = a.call(
        "inputs.check",
        json!({"game": "PPSA21567", "id": "dump", "path": empty.path()}),
    );
    assert_eq!(
        r["result"],
        json!({"id": "dump", "state": "missing", "message": "No Astro Bot dump in this folder."})
    );
    for bad in [
        json!({"game": "PPSA21567", "id": "other", "path": f.dump}),
        json!({"game": "PPSA21567", "id": "dump", "path": "relative/dump"}),
    ] {
        assert_eq!(
            a.call("inputs.check", bad)["error"]["code"],
            "invalid-params"
        );
    }

    let r = check_dump(&mut a, &f);
    assert_eq!(
        r["result"],
        json!({"id": "dump", "state": "ok", "version": "1.019"})
    );
    let game = &a.call("library.list", json!({}))["result"]["games"][0];
    assert_eq!(game["version"], "1.019");
    assert_eq!(
        game["build"],
        json!({"state": "missing", "version": "1.019"})
    );
    assert_eq!(game["mods"], true);
    // AGS takes art only from the extension's folders, and the dump is a game input, not one.
    let data = f.data.canonicalize().unwrap();
    for key in ["cover", "icon"] {
        let art = std::path::Path::new(game[key].as_str().unwrap());
        assert!(
            art.starts_with(&data),
            "{key} {} is outside {}",
            art.display(),
            data.display()
        );
        assert_eq!(
            std::fs::read(art).unwrap(),
            std::fs::read(f.dump.join("sce_sys/icon0.png")).unwrap()
        );
    }
}

#[test]
fn mods_list_offers_the_advanced_patches_for_the_dump_version() {
    let f = Fixture::new();
    let mut a = Adapter::spawn(&f);
    assert_eq!(
        a.call("mods.list", json!({"game": "PPSA21567"}))["result"],
        json!([])
    );
    check_dump(&mut a, &f);
    let mods = a.call("mods.list", json!({"game": "PPSA21567"}))["result"].clone();
    let ids: Vec<_> = mods
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "pad.r1x",
            "fix.havok_contact",
            "fix.havok_tree",
            "fix.bot_rescue",
            "tex.2k",
            "video.speed"
        ]
    );
    assert_eq!(
        mods[0],
        json!({"id": "pad.r1x", "title": "R1 + X switches the game timing", "version": "1.019",
            "source": "AstroPort", "default_on": true})
    );
    assert_eq!(mods[4]["default_on"], false);

    // The 1.018 patch file has no ultrawide mod and the list follows the dump.
    fs::write(
        f.dump.join("sce_sys/param.json"),
        r#"{"titleId":"PPSA21567","contentVersion":"01.018.000"}"#,
    )
    .unwrap();
    let older = a.call("mods.list", json!({"game": "PPSA21567"}))["result"].clone();
    assert!(older
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["version"] == "1.018"));
    assert_eq!(
        a.call("mods.list", json!({"game": "CUSA00001"}))["error"]["code"],
        "not-found"
    );
}

#[test]
fn device_defaults_come_from_facts() {
    let f = Fixture::new();
    let lighting = |device: Value| {
        let mut a = Adapter::spawn(&f);
        hello(&mut a, device);
        check_dump(&mut a, &f);
        let page = a.call("page.describe", json!({"game": "PPSA21567"}))["result"].clone();
        let lighting = page["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["items"].as_array().unwrap())
            .find(|i| i["id"] == "graphics.lighting")
            .unwrap()["default"]
            .clone();
        (lighting, page["standard"].get("perf.upscaler").is_some())
    };
    assert_eq!(
        lighting(facts("nvidia", 24576, "GenuineIntel")),
        (json!("original"), true)
    );
    assert_eq!(
        lighting(facts("amd", 8192, "AuthenticAMD")),
        (json!("fast"), false)
    );
}

#[test]
fn build_writes_into_the_given_folder() {
    let f = Fixture::new();
    let mut a = Adapter::spawn(&f);
    hello(&mut a, facts("amd", 8192, "AuthenticAMD"));
    let out = f.build.clone();
    let params = json!({"action": "build", "location": out, "version": "1.019",
        "inputs": {"dump": f.dump}, "payload": null, "device": facts("amd", 8192, "AuthenticAMD")});
    let r = job_plan(&mut a, "build", params.clone());
    let plan = &r["result"];
    assert_eq!(
        plan["argv"],
        json!([
            f.install.join("bin/astroport-run"),
            "build",
            "--dump",
            f.dump,
            "--install",
            f.install,
            "--data",
            f.data,
            "--out",
            out,
            "--cpu-vendor",
            "AuthenticAMD"
        ]),
        "{r}"
    );
    assert_eq!(plan["writable"], json!([out, f.data.join("saves")]));
    assert_eq!(plan["label"], "Build game files");
    assert_eq!(plan["changes_software"], true);

    let mut rebuild = params.clone();
    rebuild["action"] = json!("rebuild");
    let r = job_plan(&mut a, "rebuild", rebuild);
    assert_eq!(r["result"]["label"], "Rebuild game files", "{r}");

    // Without a folder from AGS there is nowhere to build.
    let mut nowhere = params.clone();
    nowhere.as_object_mut().unwrap().remove("location");
    assert_eq!(
        job_plan(&mut a, "build", nowhere)["error"]["code"],
        "invalid-params"
    );
    // The dump comes from the inputs, not from a stored folder.
    let mut no_dump = params;
    no_dump["inputs"] = json!({});
    assert_eq!(
        job_plan(&mut a, "build", no_dump)["error"],
        json!({"code": "failed", "message": "Choose the folder of your Astro Bot dump."})
    );
}

#[test]
fn clean_plans_removal_of_the_build_folder() {
    let f = Fixture::new();
    let mut a = Adapter::spawn(&f);
    let r = job_plan(
        &mut a,
        "clean",
        json!({"action": "clean", "inputs": {"dump": f.dump}, "payload": null}),
    );
    let plan = &r["result"];
    // AGS removes its build folders itself; the runner removes what protocol 2 built here.
    assert_eq!(
        plan["argv"],
        json!([
            f.install.join("bin/astroport-run"),
            "clean",
            "--data",
            f.data
        ]),
        "{r}"
    );
    assert_eq!(plan["writable"], json!([f.data.join("generated")]));
    assert_eq!(plan["label"], "Clean game files");
    assert_eq!(
        job_plan(&mut a, "update", json!({"action": "update", "inputs": {}}))["error"]["code"],
        "not-found"
    );
}

#[test]
fn launch_runs_the_build_folder_from_ags_and_the_profile_mods() {
    let f = Fixture::built();
    let preset = f.install.join("presets/u59-preset.PPSA21567.json");
    let mut values: Value = serde_json::from_slice(&fs::read(&preset).unwrap()).unwrap();
    values["KYTY_PIPELINE_LIST_PREPARE"] = json!("1");
    fs::write(&preset, serde_json::to_vec(&values).unwrap()).unwrap();
    let mut a = Adapter::spawn(&f);
    let launch = |a: &mut Adapter, extra: Value| {
        let mut params = json!({
            "game": "PPSA21567", "standard": {}, "values": {}, "capture": "gamescope",
            "controllers": ["dualsense"], "inputs": {"dump": f.dump}, "build_dir": f.build,
            "device": facts("amd", 8192, "AuthenticAMD")
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        a.call("launch.plan", params)
    };
    let r = launch(&mut a, json!({}));
    assert_eq!(
        r["result"]["argv"],
        json!([f.build.join("AstroBot")]),
        "{r}"
    );
    assert_eq!(r["result"]["cwd"], json!(f.build));
    assert_eq!(
        r["result"]["writable"],
        json!([f.build, f.data.join("saves")])
    );
    for capture in ["gamescope", "native"] {
        let reply = launch(
            &mut a,
            json!({"play": "stream", "capture": capture, "standard": {"fullscreen": false}}),
        );
        assert_eq!(reply["result"]["native_frames"], false, "{reply}");
        assert_eq!(
            reply["result"]["env"]["ASTROPORT_FULLSCREEN"], "1",
            "{reply}"
        );
        assert!(
            reply["result"]["env"]
                .get("KYTY_PIPELINE_LIST_PREPARE")
                .is_none(),
            "{reply}"
        );
    }
    let local = launch(
        &mut a,
        json!({"play": "local", "standard": {"fullscreen": false}}),
    );
    assert_eq!(local["result"]["native_frames"], false, "{local}");
    assert_eq!(
        local["result"]["env"]["ASTROPORT_FULLSCREEN"], "0",
        "{local}"
    );
    // A profile with every mod off skips the default ones.
    let off = launch(
        &mut a,
        json!({"profile": {"id": "default", "values": {}, "mods": [
            {"id": "pad.r1x", "on": false}, {"id": "fix.havok_contact", "on": false}
        ]}}),
    );
    let skip = off["result"]["env"]["ASTRO_PATCH_SKIP"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(skip.contains("havok contact query"), "{off}");
    let on = launch(
        &mut a,
        json!({"profile": {"id": "default", "values": {}, "mods": [{"id": "fix.havok_contact", "on": true}]}}),
    );
    assert!(on["result"]["env"]["ASTRO_PATCH_ENABLE"]
        .as_str()
        .unwrap()
        .contains("havok contact query"));
    // No build folder from AGS: nothing to run.
    let r = launch(&mut a, json!({"build_dir": null}));
    assert_eq!(
        r["error"],
        json!({"code": "failed", "message": "Build the game files first."})
    );
}
