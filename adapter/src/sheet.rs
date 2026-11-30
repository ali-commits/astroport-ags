use serde_json::{json, Value};
use std::path::Path;

// sheet §3.2: job.plan params {job, game, params, cleanup, resume} and result JobPlan {label, steps, argv, env, cwd, writable, admission (four bools), notify, changes_software, resumable, cleanup}.
// sheet §3.2: job is the id of the button with job: true that was pressed ("build"); game is the adapter game id.
// sheet §3.1: hello lists "jobs"; without it the host drops the job button.
// sheet §3.3: progress "step" is a 0-based index into steps (0..=4), past the end clamped to the last; astroport-run sends 0-based.
// sheet §3.3: a worker exit without a final outcome or error line fails as internal "The job stopped before it finished."
// sheet §3.5 (protocol 3): argv[0] <build_dir>/AstroBot runs only when AGS certified it after the job that built that folder.
// SHEET: whether the host calls library.list again after a completed job is not in the M2-5 sheet (§3.8 sends only page.changed); protocol 3 sends job.finished, then reads library.list.
// SHEET: library entry with installed false: no sheet defines how an unsupported entry hides Play (design 5.1 "no Play button"); protocol 3 says "Needs" or "Not built" instead.
fn plan(label: &str, steps: Value, argv: Value, cwd: &Path, writable: Value) -> Value {
    json!({
        "label": label,
        "steps": steps,
        "argv": argv,
        "env": {},
        "cwd": cwd,
        "writable": writable,
        "admission": {
            "blocks_launch": true,
            "pauses_while_playing": false,
            "runs_while_playing": false,
            "counts_against_downloads": false
        },
        "notify": {"completed": true, "failed": true},
        "changes_software": true,
        "resumable": false,
        "cleanup": false
    })
}

/// Build or rebuild into `out`, the folder AGS made for this build in its game location.
pub fn job_plan(
    install: &Path,
    data: &Path,
    dump: &Path,
    out: &Path,
    cpu_vendor: &str,
    rebuild: bool,
) -> Value {
    let mut argv = vec![
        json!(install.join("bin/astroport-run")),
        json!("build"),
        json!("--dump"),
        json!(dump),
        json!("--install"),
        json!(install),
        json!("--data"),
        json!(data),
        json!("--out"),
        json!(out),
    ];
    if !cpu_vendor.is_empty() {
        argv.extend([json!("--cpu-vendor"), json!(cpu_vendor)]);
    }
    let label = if rebuild {
        "Rebuild game files"
    } else {
        "Build game files"
    };
    plan(
        label,
        json!([
            "Check the game dump",
            "Unwrap the game files",
            "Convert for Linux",
            "Set up the game folder",
            "Record the result"
        ]),
        argv.into(),
        data,
        json!([out, data.join("saves")]),
    )
}

/// Clean: AGS removes its build folders; the runner removes what protocol 2 built in the data
/// folder (`generated`), which AGS kept until the adopted build had worked.
pub fn clean_plan(install: &Path, data: &Path) -> Value {
    plan(
        "Clean game files",
        json!(["Remove the game files"]),
        json!([install.join("bin/astroport-run"), "clean", "--data", data]),
        data,
        json!([data.join("generated")]),
    )
}

// sheet §6.6: With Step 5 live support, controller.haptics appears once, in the game overlay with no tab (m1 §1.2.2 and §1.3).
// sheet §1.2, §2.2: standard is a map key -> Support {level, live, applier, values, min, max, requires, method}; level honoured|override|fixed|unsupported, live a restart word, applier source|ags.
// sheet §2.8 (decision 0052): upscaling is perf.upscaling, perf.upscaler and perf.render_scale; declared on NVIDIA only (DLSS), omitted elsewhere.
// 0052 addendum: render_sizes lists the fixed render patches; AGS snaps p% of Resolution to the nearest height (ties to the larger), as launch does.
// sheet §2.5: perf.low_latency reaches launch.plan standard from M4 (honoured, applier source); its registry default is "off".
// 0052 addendum: perf.low_latency accepts a source default; AstroPort runs it on, as play.sh does.
// sheet §6.1 (AGS docs/extensions/STANDARD.md): perf.frame_generation is off|2x|3x|4x with an optional method; a source
// row replaces AGS's own lsfg row for the key (one row per key), so declaring Kyty's FSR 3 frame generation means AGS
// no longer injects lsfg for this game. Local play only, as verified; no `default` (not allowed for this key), so "off".
pub fn standard_support(nvidia: bool) -> Value {
    let mut standard = json!({
        "display.resolution": {"level": "honoured", "live": "live", "applier": "source"},
        "display.fps": {"level": "honoured", "live": "next_launch", "applier": "source", "values": [30, 60]},
        "perf.low_latency": {"level": "honoured", "live": "next_launch", "applier": "source", "values": ["off", "on"], "default": "on"},
        "perf.frame_generation": {"level": "honoured", "live": "next_launch", "applier": "source", "values": ["off", "2x"], "method": "fsr", "requires": {"play": "local"}}
    });
    if nvidia {
        standard["perf.upscaling"] = json!({"level": "honoured", "default": false});
        standard["perf.upscaler"] =
            json!({"level": "honoured", "values": ["dlss"], "method": "dlss"});
        standard["perf.render_scale"] = json!({"level": "honoured", "choices": [
            {"value": 50, "label": "Performance"},
            {"value": 63, "label": "Balanced"},
            {"value": 87, "label": "Quality"}
        ], "default": 63, "render_sizes": ["1920x1080", "2432x1368", "3328x1872", "3840x2160"]});
    }
    standard
}
