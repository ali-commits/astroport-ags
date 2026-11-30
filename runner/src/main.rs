use astroport_run::build::{build, clean, status, BuildArgs};
use astroport_run::layout::default_font_roots;
use astroport_run::{progress::Progress, JobError};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: astroport-run build --dump <DIR> --data <DIR> --out <DIR> [--cpu-vendor <VENDOR>] [--install <DIR>] | status --dump <DIR> --out <DIR> --version <V> [--install <DIR>] | clean --data <DIR>";

enum Command {
    Build,
    Status,
    Clean,
}

#[derive(Default)]
struct Args {
    dump: Option<PathBuf>,
    data: Option<PathBuf>,
    out: Option<PathBuf>,
    install: Option<PathBuf>,
    version: Option<String>,
    cpu_vendor: Option<String>,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Option<(Command, Args)> {
    let command = match args.next()?.as_str() {
        "build" => Command::Build,
        "status" => Command::Status,
        "clean" => Command::Clean,
        _ => return None,
    };
    let mut parsed = Args::default();
    let (mut dump, mut data, mut out, mut install) = (None, None, None, None);
    while let Some(flag) = args.next() {
        let slot = match (flag.as_str(), &command) {
            ("--data", Command::Build | Command::Clean) => &mut data,
            ("--dump", Command::Build | Command::Status) => &mut dump,
            ("--out", Command::Build | Command::Status) => &mut out,
            ("--install", Command::Build | Command::Status) => &mut install,
            ("--version", Command::Status) => &mut parsed.version,
            ("--cpu-vendor", Command::Build) => &mut parsed.cpu_vendor,
            _ => return None,
        };
        let value = args.next()?;
        if slot.is_some() || value.is_empty() || value.starts_with("--") {
            return None;
        }
        *slot = Some(value);
    }
    (parsed.dump, parsed.data, parsed.out, parsed.install) = (
        dump.map(PathBuf::from),
        data.map(PathBuf::from),
        out.map(PathBuf::from),
        install.map(PathBuf::from),
    );
    let complete = match command {
        Command::Build => parsed.dump.is_some() && parsed.data.is_some() && parsed.out.is_some(),
        Command::Status => {
            parsed.dump.is_some() && parsed.out.is_some() && parsed.version.is_some()
        }
        Command::Clean => parsed.data.is_some(),
    };
    complete.then_some((command, parsed))
}

fn default_install() -> Result<PathBuf, JobError> {
    let executable = env::current_exe()?;
    executable
        .parent()
        .and_then(|dir| dir.parent())
        .map(PathBuf::from)
        .ok_or_else(|| JobError {
            category: "internal",
            message: "Cannot determine the install folder".into(),
        })
}

fn main() -> ExitCode {
    let Some((command, args)) = parse_args(env::args().skip(1)) else {
        Progress::from_env().error(&JobError {
            category: "internal",
            message: USAGE.into(),
        });
        return ExitCode::from(2);
    };
    let install = args.install.map_or_else(default_install, Ok);

    if let Command::Status = command {
        let state = install.map_or("missing", |install| {
            status(
                &args.dump.unwrap_or_default(),
                &args.out.unwrap_or_default(),
                &args.version.unwrap_or_default(),
                &install,
            )
        });
        println!(r#"{{"state":"{state}"}}"#);
        return ExitCode::SUCCESS;
    }

    let mut progress = Progress::from_env();
    let result = match command {
        Command::Clean => clean(&args.data.unwrap_or_default()).map_err(JobError::from),
        _ => install.and_then(|install| {
            build(
                &BuildArgs {
                    dump: args.dump.unwrap_or_default(),
                    data: args.data.unwrap_or_default(),
                    install,
                    out: args.out.unwrap_or_default(),
                    cpu_vendor: args.cpu_vendor.unwrap_or_default(),
                },
                &default_font_roots(),
                &mut progress,
            )
            .map(drop)
        }),
    };
    match result {
        Ok(()) => {
            progress.completed();
            ExitCode::SUCCESS
        }
        Err(error) => {
            progress.error(&error);
            ExitCode::FAILURE
        }
    }
}
