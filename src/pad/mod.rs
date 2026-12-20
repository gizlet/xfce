//! Controller bridge for `launch --pad`, running under the app UID outside
//! Debian. Only the one-way keyboard UI stream crosses the container boundary.
mod controls;
#[cfg(test)]
mod tests;

use controls::{controller_config, Controls, Output};
use gizlet_device_input::{Input, InputConfig};
use std::env;
use std::fs::{self, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(10);

fn required(name: &str) -> Result<PathBuf, String> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("missing {name}"))
}

/// Gizlet broker v1. The device is destroyed by the broker on EOF, even when
/// the host ends the whole scope with SIGKILL. Never open /dev/uinput.
fn create_device(mut socket: UnixStream) -> io::Result<UnixStream> {
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.set_write_timeout(Some(Duration::from_millis(200)))?;
    socket.write_all(b"CREATE combo Gizlet XFCE\n")?;
    let mut reply = String::new();
    BufReader::new(&socket).take(512).read_line(&mut reply)?;
    if reply != "OK\n" {
        return Err(io::Error::other(format!(
            "CREATE rejected ({})",
            reply.trim()
        )));
    }
    Ok(socket)
}

/// The app UI socket delivers focus notifications even while sysui has the
/// physical controllers. Old systems without the socket still handle FN.
#[derive(Default)]
struct Focus {
    socket: Option<UnixStream>,
    retry: Duration,
    line: Vec<u8>,
    suspended: bool,
}

impl Focus {
    // Report transitions even for off + on in the same read. A missed release
    // while unfocused must invalidate the cached evdev state in either case.
    fn poll(&mut self, path: &Path, now: Duration) -> bool {
        if self.socket.is_none() && now >= self.retry {
            self.retry = now + Duration::from_secs(1);
            if let Ok(socket) = UnixStream::connect(path) {
                if socket.set_nonblocking(true).is_ok() {
                    self.socket = Some(socket);
                }
            }
        }
        let Some(socket) = self.socket.as_mut() else {
            return false;
        };
        let mut data = [0; 4096];
        let count = match socket.read(&mut data) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return false
            }
            Ok(0) | Err(_) => {
                self.socket = None;
                self.line.clear();
                self.suspended = false;
                return true;
            }
            Ok(count) => count,
        };
        let mut changed = false;
        for &byte in &data[..count] {
            if byte == b'\n' {
                match self.line.as_slice() {
                    b"focus off" | b"background" => {
                        self.suspended = true;
                        changed = true;
                    }
                    b"focus on" | b"foreground" => {
                        self.suspended = false;
                        changed = true;
                    }
                    _ => (),
                }
                self.line.clear();
            } else if self.line.len() < 1024 {
                self.line.push(byte);
            }
        }
        changed
    }
}

struct Keyboard {
    listener: UnixListener,
    client: Option<UnixStream>,
}

impl Keyboard {
    fn bind(dir: &Path) -> io::Result<Self> {
        // The supervisor supplies a private per-session directory and binds
        // it read-only into Debian. Desktop UID 1000 maps to the app UID.
        let path = dir.join("keyboard.sock");
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            client: None,
        })
    }

    fn ready(&mut self) -> io::Result<bool> {
        if let Some(client) = &mut self.client {
            // EOF, error or unexpected data: leave typing mode before
            // admitting another client. No commands from Debian are accepted.
            if matches!(client.read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
                return Ok(true);
            }
            self.client = None;
            return Ok(false);
        }
        match self.listener.accept() {
            Ok((client, _)) => {
                client.set_nonblocking(true)?;
                self.client = Some(client);
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn send(&mut self, commands: &[u8]) -> bool {
        if let Some(client) = &mut self.client {
            if client.write_all(commands).is_ok() {
                return true;
            }
            self.client = None;
        }
        false
    }
}

pub fn run() -> Result<(), String> {
    let path = required("GIZLET_UINPUT_SOCK")?;
    let mut device = UnixStream::connect(path)
        .and_then(create_device)
        .map_err(|e| format!("Gizlet virtual input: {e}"))?;
    let mut keyboard = Keyboard::bind(&required("GIZLET_XFCE_IPC")?)
        .map_err(|e| format!("keyboard socket: {e}"))?;
    let app_socket =
        required("GIZLET_APP_SOCKET").unwrap_or_else(|_| "/run/gizlet/app.sock".into());
    let mut focus = Focus::default();
    let mut controls = Controls::default();
    let mut input = None;
    let mut resume_at = Duration::ZERO;
    let mut out = Output::default();
    let start = Instant::now();
    let mut last = Duration::ZERO;
    loop {
        let now = start.elapsed();
        if focus.poll(&app_socket, now) {
            controls.reset(&mut out);
            input = None;
            resume_at = now + Duration::from_millis(80);
        }
        let ready = keyboard
            .ready()
            .map_err(|e| format!("keyboard connection: {e}"))?;
        if !focus.suspended && now >= resume_at {
            let fresh = input.is_none();
            let reader =
                input.get_or_insert_with(|| Input::new(controller_config(InputConfig::load())));
            let frame = reader.read(now.as_secs_f64());
            // Sysui can announce focus on before it releases the controllers.
            // A key pressed in the menu might be held in an initial evdev
            // snapshot but its release hidden. Re-snapshot until all are up.
            if fresh && frame.pads.bits() != 0 {
                input = None;
                resume_at = now + Duration::from_millis(120);
            } else {
                controls.frame(frame, now - last, ready, &mut out);
            }
        }
        if !out.events.is_empty() {
            device
                .write_all(out.events.as_bytes())
                .map_err(|e| format!("virtual input: {e}"))?;
            out.events.clear();
        }
        if !out.keyboard.is_empty() {
            if !keyboard.send(&out.keyboard) {
                controls.reset(&mut out);
            }
            out.keyboard.clear();
        }
        last = now;
        std::thread::sleep(TICK.saturating_sub(start.elapsed() - now));
    }
}
