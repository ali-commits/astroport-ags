//! Stand-in AGS host for Kyty's session socket (protocol 2), to test the game under a session
//! without the installed AGS. Kyty is the client; this binds a 0600 SOCK_SEQPACKET socket in a
//! fresh 0700 folder, prints the variables to give the game, waits for it and runs the checks.
//!
//! One summary line per check (PASS/FAIL); exit status 1 if any check failed, 2 on bad usage.
//! Like embed_smoke.rs it writes its JSON by hand and reads fields with plain string searches.

use std::ffi::c_int;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: session_host [--reconnect N] [--settings] [--socket-dir DIR] [--wait SECS]
  --reconnect N    detach and re-attach N times, checking the hello and metrics each time
  --settings       exercise settings.apply for FPS, resolution and controller haptics
  --socket-dir DIR the folder to create (must not exist), defaults to a fresh one under
                   $XDG_RUNTIME_DIR or the temp folder
  --wait SECS      how long to wait for the game's first hello (default 600)
Prints 'export AGS_SESSION_SOCKET=... AGS_SESSION_PROTOCOL=2' first, then waits for the game.";

#[derive(Default)]
struct Options {
    reconnect: u32,
    settings: bool,
    dir: Option<String>,
    wait: u64,
}

fn options() -> Options {
    let mut options = Options { wait: 600, ..Default::default() };
    let mut args = std::env::args().skip(1);
    let usage = |what: &str| -> ! {
        eprintln!("session_host: {what}\n{USAGE}");
        std::process::exit(2)
    };
    let number = |args: &mut dyn Iterator<Item = String>, flag: &str| -> u64 {
        args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage(&format!("{flag} needs a number")))
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--reconnect" => options.reconnect = number(&mut args, "--reconnect") as u32,
            "--settings" => options.settings = true,
            "--wait" => options.wait = number(&mut args, "--wait"),
            "--socket-dir" => options.dir = Some(args.next().unwrap_or_else(|| usage("--socket-dir needs a folder"))),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0)
            }
            _ => usage(&format!("unknown argument {arg}")),
        }
    }
    options
}

/// Raw JSON value of `key` (first match, nested included): enough for Kyty's compact,
/// flat-valued packets. Strings keep their quotes.
fn field<'a>(packet: &'a str, key: &str) -> Option<&'a str> {
    let start = packet.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = &packet[start..];
    Some(&rest[..rest.find([',', '}']).unwrap_or(rest.len())])
}

fn number(packet: &str, key: &str) -> Option<u64> {
    field(packet, key)?.parse().ok()
}

fn kind(packet: &str) -> &str {
    field(packet, "type").unwrap_or("").trim_matches('"')
}

struct Checks {
    failed: u32,
}

impl Checks {
    fn check(&mut self, ok: bool, what: &str) -> bool {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        self.failed += !ok as u32;
        ok
    }
}

/// One attached connection and what it has seen.
struct Session {
    fd: c_int,
    closed: bool,
    last_fps: Option<f64>,
}

impl Session {
    fn send(&mut self, packet: &str) -> bool {
        println!("  host -> {packet}");
        let sent = unsafe { libc::send(self.fd, packet.as_ptr().cast(), packet.len(), libc::MSG_NOSIGNAL) };
        sent == packet.len() as isize
    }

    /// One descriptor-free packet before `deadline`.
    fn receive(&mut self, deadline: Instant) -> Option<String> {
        if self.closed {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as c_int;
        let mut poller = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut poller, 1, left) } <= 0 {
            return None;
        }
        let mut bytes = [0u8; 8192];
        let mut iov = libc::iovec { iov_base: bytes.as_mut_ptr().cast(), iov_len: bytes.len() };
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        let count = unsafe { libc::recvmsg(self.fd, &mut message, 0) };
        if count <= 0 {
            println!("  game closed the connection");
            self.closed = true;
            return None;
        }
        // Linux closes any received descriptors when there is no control buffer.
        if message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
            println!("  game sent a truncated packet or unexpected descriptors");
            self.closed = true;
            return None;
        }
        let text = String::from_utf8_lossy(&bytes[..count as usize]).into_owned();
        if kind(&text) == "frame" {
            println!("  game sent an unexpected frame packet");
            self.closed = true;
            return None;
        }
        if kind(&text) == "metrics" {
            self.last_fps = field(&text, "game_fps").and_then(|v| v.parse().ok());
        }
        println!("  game -> {text}");
        Some(text)
    }

    /// The next packet of type `wanted` before `deadline`; also observes any intervening metrics.
    fn wait_for(&mut self, wanted: &str, deadline: Instant) -> Option<String> {
        while let Some(packet) = self.receive(deadline) {
            if kind(&packet) == wanted {
                return Some(packet);
            }
        }
        None
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}

/// The session socket Kyty's transport accepts: a 0600 SOCK_SEQPACKET socket in a 0700 folder.
fn listen(dir: &std::path::Path) -> c_int {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(dir) {
        eprintln!("session_host: cannot create {}: {e}", dir.display());
        std::process::exit(2);
    }
    let path = dir.join("s");
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as u16;
    let bytes = path.to_str().unwrap().as_bytes();
    if bytes.len() >= address.sun_path.len() {
        eprintln!("session_host: socket path too long: {}", path.display());
        let _ = std::fs::remove_dir_all(dir);
        std::process::exit(2);
    }
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = *from as _;
    }
    let size = std::mem::size_of::<libc::sockaddr_un>() as u32;
    let bound = unsafe { libc::bind(fd, (&address as *const libc::sockaddr_un).cast(), size) };
    if bound != 0 || std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err() || unsafe { libc::listen(fd, 1) } != 0 {
        eprintln!("session_host: bind or listen on {} failed", path.display());
        let _ = std::fs::remove_dir_all(dir);
        std::process::exit(2);
    }
    println!("export AGS_SESSION_SOCKET={} AGS_SESSION_PROTOCOL=2", path.display());
    fd
}

/// Accepts the game and checks the protocol 2 handshake.
fn attach(listener: c_int, wait: Duration, round: &str, checks: &mut Checks) -> Option<Session> {
    let deadline = Instant::now() + wait;
    let mut poller = libc::pollfd { fd: listener, events: libc::POLLIN, revents: 0 };
    let left = wait.as_millis().min(i32::MAX as u128) as c_int;
    let connected = unsafe { libc::poll(&mut poller, 1, left) } == 1;
    // The folder is 0700, so only this user can connect: no SO_PEERCRED check needed here.
    let fd = if connected { unsafe { libc::accept4(listener, std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC) } } else { -1 };
    if !checks.check(fd >= 0, &format!("{round}: the game connected within {} s", wait.as_secs())) {
        return None;
    }
    let mut session = Session { fd, closed: false, last_fps: None };
    session.send(r#"{"type":"welcome","version":2}"#);
    let hello = session.wait_for("hello", deadline)?;
    let valid = number(&hello, "version") == Some(2) && field(&hello, "frames") == Some("false");
    if !checks.check(valid, &format!("{round}: protocol 2 hello without frames or descriptors")) {
        return None;
    }
    session.send(r#"{"type":"accepted","version":2,"frames":false}"#);
    Some(session)
}

fn metrics_check(session: &mut Session, round: &str, checks: &mut Checks) {
    // The first sample is only the baseline: the first packet comes after about 2 intervals.
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.last_fps.is_none() && session.receive(deadline).is_some() {}
    let fps = session.last_fps;
    checks.check(fps.is_some_and(|fps| fps > 0.0), &format!("{round}: metrics arrive, game_fps {fps:?}"));
}

fn settings(session: &mut Session, checks: &mut Checks) {
    let cases = [
        (1, "display.fps", "30"),
        (2, "display.fps", "60"),
        (3, "display.resolution", "\"1280x720\""),
        (4, "controller.haptics", "200"),
    ];
    for (id, key, value) in cases {
        session.send(&format!(r#"{{"type":"settings.apply","id":{id},"values":{{"{key}":{value}}}}}"#));
        let reply = session.wait_for("settings.applied", Instant::now() + Duration::from_secs(5));
        let Some(reply) = reply else {
            checks.check(false, &format!("settings {key}={value}: no settings.applied within 5 s"));
            continue;
        };
        let answered = number(&reply, "id") == Some(id) && reply.contains(&format!("\"{key}\":"));
        // One key per apply, so the cut at the first ',' or '}' still covers the whole object.
        let applied = field(&reply, "applied").is_some_and(|v| v.contains(key));
        checks.check(answered, &format!("settings {key}={value}: {}", if applied { "applied" } else { "answered, not in applied (see the reply)" }));
        // An applied resolution or a changed FPS is followed by "output".
        if applied && key != "controller.haptics" {
            let output = session.wait_for("output", Instant::now() + Duration::from_secs(2));
            // Kyty's output size is the game's configured render size (Config::GetScreenWidth), not
            // the window, so only the fps is compared; for a resolution the message itself is checked.
            let want = if key == "display.fps" { format!("\"fps\":{value}") } else { "\"width\":".into() };
            let ok = output.as_ref().is_some_and(|o| o.contains(&want));
            // display.fps 30 when the cap already is 30 changes nothing and sends no output.
            if id != 1 || output.is_some() {
                checks.check(ok, &format!("settings {key}={value}: output message with {want}"));
            }
        }
    }
}

fn main() {
    let options = options();
    let dir = options.dir.clone().map(std::path::PathBuf::from).unwrap_or_else(|| {
        let base = std::env::var_os("XDG_RUNTIME_DIR").map(Into::into).unwrap_or_else(std::env::temp_dir);
        base.join(format!("kyty-session-host.{}", std::process::id()))
    });
    let listener = listen(&dir);
    let mut checks = Checks { failed: 0 };
    let wait = Duration::from_secs(options.wait);
    let run = |checks: &mut Checks| {
        let mut session = attach(listener, wait, "attach", checks)?;
        session.send(r#"{"type":"metrics.subscribe","keys":["game_fps","frame_time_ms"],"interval_ms":1000}"#);
        metrics_check(&mut session, "attach", checks);
        if options.settings {
            settings(&mut session, checks);
        }
        for round in 1..=options.reconnect {
            drop(session); // detach: Kyty sees POLLHUP and reconnects after about 1 s
            let name = format!("reconnect {round}/{}", options.reconnect);
            session = attach(listener, Duration::from_secs(60), &name, checks)?;
            session.send(r#"{"type":"metrics.subscribe","keys":["game_fps"],"interval_ms":1000}"#);
            metrics_check(&mut session, &name, checks);
        }
        Some(())
    };
    let completed = run(&mut checks).is_some();
    if !completed && checks.failed == 0 {
        checks.check(false, "the game answered before the timeout (no hello, or it closed the connection)");
    }
    unsafe { libc::close(listener) };
    let _ = std::fs::remove_dir_all(&dir);
    println!("session_host: {}", if checks.failed == 0 { "ALL PASS".into() } else { format!("{} FAILED", checks.failed) });
    std::process::exit((checks.failed > 0) as i32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_of_kyty_packets() {
        let metrics = r#"{"t_ms":5,"type":"metrics","values":{"frame_time_ms":16.6,"game_fps":60.2}}"#;
        assert_eq!(field(metrics, "game_fps"), Some("60.2"));
        let hello = r#"{"frames":false,"type":"hello","version":2}"#;
        assert_eq!(kind(hello), "hello");
        assert_eq!(number(hello, "version"), Some(2));
        assert_eq!(field(hello, "frames"), Some("false"));
        assert_eq!(field(metrics, "missing"), None);
    }
}
