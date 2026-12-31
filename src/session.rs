//! PID 1 inside Debian. Weston runs as the original, unprivileged app user
//! outside the container. Only the private X server sees its Wayland socket.
use crate::{admin, contract::*, host, mounts::checked};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

const XAUTH: &str = "/run/user/1000/Xauthority";
const RUNTIME: &str = "/run/user/1000";
const USER_HOME: &str = "/home/gizlet";
const KEYBOARD_SOCK: &str = "/run/gizlet/desktop/keyboard.sock";
const KEYBOARD_BIN: &str = "/usr/local/libexec/gizlet-keyboard";
const KEYBOARD_BUFFER_MAX: usize = 256;

fn login(exe: &str, language: &str) -> Command {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .current_dir(USER_HOME)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("SHELL", "/bin/bash")
        .env("HOME", USER_HOME)
        .env("USER", "gizlet")
        .env("LOGNAME", "gizlet")
        .env("LANG", language)
        .env(
            "GIZLET_LANG",
            if language.starts_with("zh") {
                "zh-CN"
            } else {
                "en"
            },
        )
        .env("XDG_RUNTIME_DIR", RUNTIME)
        .env("XDG_SESSION_TYPE", "x11")
        .env("XAUTHORITY", XAUTH)
        .env("NO_AT_BRIDGE", "1")
        .env("MALLOC_ARENA_MAX", "2")
        .env("PIPEWIRE_RUNTIME_DIR", "/run/pipewire")
        .env("PIPEWIRE_REMOTE", "pipewire-0");
    // SAFETY: no allocation between fork and exec. Keep only the normal
    // hardware groups inherited from the app. A user switch clears ns caps.
    unsafe {
        cmd.pre_exec(|| {
            libc::umask(0o077);
            checked(libc::setresgid(LOGIN, LOGIN, LOGIN))?;
            checked(libc::setresuid(LOGIN, LOGIN, LOGIN))?;
            Ok(())
        });
    }
    cmd
}

fn auth() -> io::Result<()> {
    let mut cookie = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut cookie)?;
    let mut auth = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(XAUTH)?;
    // FamilyWild, no address or display number, single-use per private server.
    auth.write_all(b"\xff\xff\x00\x00\x00\x00\x00\x12MIT-MAGIC-COOKIE-1\x00\x10")?;
    auth.write_all(&cookie)?;
    checked(unsafe { libc::fchown(auth.as_raw_fd(), LOGIN, LOGIN) })
}

fn xserver(language: &str) -> io::Result<(Child, String)> {
    auth()?;
    let mut cmd = login("/run/gizlet/runtime/lib/ld-linux-aarch64.so.1", language);
    cmd.args([
        "--library-path",
        "/run/gizlet/runtime/lib:/run/gizlet/weston/usr/lib/aarch64-linux-gnu",
        "/run/gizlet/weston/usr/bin/Xwayland",
        "-fullscreen",
        "-displayfd",
        "1",
        "-auth",
        XAUTH,
        "-nolisten",
        "tcp",
        "-noreset",
        "-xkbdir",
        "/usr/share/X11/xkb",
    ])
    .env("WAYLAND_DISPLAY", "wayland-gizlet")
    .env(
        "__EGL_VENDOR_LIBRARY_DIRS",
        "/run/gizlet/runtime/share/glvnd/egl_vendor.d",
    )
    .env("LIBGL_DRIVERS_PATH", "/run/gizlet/runtime/lib/dri")
    .env("GBM_BACKENDS_PATH", "/run/gizlet/runtime/lib/gbm")
    .env("DRIRC_CONFIGDIR", "/run/gizlet/runtime/share/drirc.d")
    .env("XKB_CONFIG_ROOT", "/usr/share/X11/xkb")
    .stdin(Stdio::null())
    .stdout(Stdio::piped());
    let mut child = cmd.spawn()?;
    let mut output = child
        .stdout
        .take()
        .ok_or_else(|| invalid("Missing X display pipe"))?;
    let mut file = libc::pollfd {
        fd: output.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut number = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(12);
    while !host::stopped() && Instant::now() < deadline && number.len() < 6 {
        if child.try_wait()?.is_some() {
            return Err(invalid("Xwayland startup failed"));
        }
        if unsafe { libc::poll(&mut file, 1, 100) } > 0 {
            let mut ch = [0u8];
            output.read_exact(&mut ch)?;
            if ch[0] == b'\n' && !number.is_empty() {
                let display = format!(":{}", String::from_utf8_lossy(&number));
                return Ok((child, display));
            }
            if !ch[0].is_ascii_digit() {
                break;
            }
            number.push(ch[0]);
        }
    }
    Err(invalid("Timed out waiting for a local X display"))
}

fn signal(pid: u32) {
    if pid > 1 {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
}

fn set_nonblocking(fd: i32) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    checked(unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) })
}

/// Holds `keyboard.sock` open inside PID 1 so `pad` stays ready without keeping
/// a 40+ MiB Python/GTK process resident while the on-screen keyboard is unused.
struct KeyboardBridge<'a> {
    display: &'a str,
    language: &'a str,
    sock: Option<UnixStream>,
    next_connect: Instant,
    state: KeyboardState,
    child_pid: Option<u32>,
    child_stdin: Option<ChildStdin>,
    pending: VecDeque<u8>,
}

impl<'a> KeyboardBridge<'a> {
    fn new(display: &'a str, language: &'a str) -> Self {
        Self {
            display,
            language,
            sock: None,
            next_connect: Instant::now(),
            state: KeyboardState::default(),
            child_pid: None,
            child_stdin: None,
            pending: VecDeque::new(),
        }
    }

    fn sock_fd(&self) -> Option<i32> {
        self.sock.as_ref().map(|s| s.as_raw_fd())
    }

    fn write_fd(&self) -> Option<i32> {
        if self.pending.is_empty() {
            None
        } else {
            self.child_stdin.as_ref().map(|w| w.as_raw_fd())
        }
    }

    fn connect(&mut self, now: Instant) {
        if self.sock.is_some() || now < self.next_connect {
            return;
        }
        self.next_connect = now + Duration::from_millis(500);
        if let Ok(stream) = UnixStream::connect(KEYBOARD_SOCK) {
            if stream.set_nonblocking(true).is_ok() {
                self.sock = Some(stream);
            }
        }
    }

    fn spawn_child(&mut self) -> io::Result<()> {
        let mut cmd = login(KEYBOARD_BIN, self.language);
        cmd.arg("--stdio")
            .env("DISPLAY", self.display)
            .env("GDK_BACKEND", "x11")
            .stdin(Stdio::piped());
        let mut child = cmd.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| invalid("Missing keyboard stdin pipe"))?;
        set_nonblocking(stdin.as_raw_fd())?;
        self.child_pid = Some(child.id());
        self.child_stdin = Some(stdin);
        Ok(())
    }

    fn queue_byte(&mut self, byte: u8) {
        if self.pending.len() >= KEYBOARD_BUFFER_MAX {
            self.pending.pop_front();
        }
        self.pending.push_back(byte);
    }

    fn flush(&mut self) {
        let Some(stdin) = self.child_stdin.as_mut() else {
            self.pending.clear();
            return;
        };
        while !self.pending.is_empty() {
            let (head, _) = self.pending.as_slices();
            match stdin.write(head) {
                Ok(0) => {
                    self.child_stdin = None;
                    self.pending.clear();
                    return;
                }
                Ok(n) => {
                    self.pending.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(_) => {
                    self.child_stdin = None;
                    self.pending.clear();
                    return;
                }
            }
        }
    }

    fn apply(&mut self, action: KeyboardAction) {
        match action {
            KeyboardAction::None => {}
            KeyboardAction::Spawn(byte) => {
                self.pending.clear();
                if let Err(e) = self.spawn_child() {
                    eprintln!("On-screen keyboard: {e}");
                    self.state.on_spawn_failed();
                    self.sock = None;
                    self.next_connect = Instant::now() + Duration::from_millis(500);
                } else {
                    self.queue_byte(byte);
                }
            }
            KeyboardAction::Respawn(byte) => {
                if let Some(pid) = self.child_pid.take() {
                    signal(pid);
                }
                self.child_stdin = None;
                self.pending.clear();
                if let Err(e) = self.spawn_child() {
                    eprintln!("On-screen keyboard: {e}");
                    self.state.on_spawn_failed();
                    self.sock = None;
                    self.next_connect = Instant::now() + Duration::from_millis(500);
                } else {
                    self.queue_byte(byte);
                }
            }
            KeyboardAction::Forward(byte) => self.queue_byte(byte),
            KeyboardAction::CloseStdin => {
                self.flush();
                self.pending.clear();
                self.child_stdin = None;
            }
            KeyboardAction::KillChild => {
                self.child_stdin = None;
                self.pending.clear();
                if let Some(pid) = self.child_pid {
                    signal(pid);
                }
            }
        }
    }

    fn poll_input(&mut self, now: Instant) {
        self.connect(now);
        let mut buf = [0u8; 64];
        let read = match self.sock.as_mut() {
            Some(sock) => match sock.read(&mut buf) {
                Ok(n) => Some(n),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    None
                }
                Err(_) => Some(0),
            },
            None => None,
        };
        match read {
            Some(0) => {
                self.sock = None;
                self.next_connect = now + Duration::from_millis(500);
                let action = self.state.on_socket_closed(now);
                self.apply(action);
            }
            Some(n) => {
                for &byte in &buf[..n] {
                    let action = self.state.on_byte(byte, now);
                    self.apply(action);
                }
            }
            None => {}
        }
        let tick = self.state.on_tick(now);
        self.apply(tick);
        self.flush();
    }

    fn reaped(&mut self, pid: u32) {
        if self.child_pid == Some(pid) {
            self.child_pid = None;
            self.child_stdin = None;
            self.pending.clear();
            if self.state.on_child_exit() {
                self.sock = None;
                self.next_connect = Instant::now() + Duration::from_millis(200);
            }
        }
    }

    fn stop(&mut self) {
        self.sock = None;
        self.child_stdin = None;
        self.pending.clear();
        if let Some(pid) = self.child_pid {
            signal(pid);
        }
    }
}

pub fn run(language: &str) -> io::Result<()> {
    host::signals()?;
    let listener = admin::listen()?;
    let (x, display) = xserver(language)?;
    let mut xfce = login("/usr/local/bin/gizlet-session", language);
    xfce.env("DISPLAY", &display)
        .env("GDK_BACKEND", "x11")
        .env("QT_QPA_PLATFORM", "xcb");
    if Path::new("/run/gizlet/volumes.sock").exists() {
        xfce.env("GIZLET_HOST_SOCK", "/run/gizlet/volumes.sock");
    }
    let session = xfce.spawn()?;
    listener.set_nonblocking(true)?;
    let mut keyboard = KeyboardBridge::new(&display, language);
    let mut admins = Vec::new();
    let mut stopping = None;
    loop {
        // Reap adopted grand-children too. A guest daemon must never keep an
        // exited desktop alive. Death of PID 1 terminates the entire PID tree.
        loop {
            let mut status = 0;
            let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
            if pid <= 0 {
                break;
            }
            admins.retain(|&p| p != pid);
            keyboard.reaped(pid as u32);
            if pid as u32 == session.id() {
                keyboard.stop();
                signal(x.id());
                return if host::stopped()
                    || (libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0)
                {
                    Ok(())
                } else {
                    Err(invalid("XFCE session ended unexpectedly"))
                };
            }
            if pid as u32 == x.id() {
                keyboard.stop();
                signal(session.id());
                return if host::stopped() {
                    Ok(())
                } else {
                    Err(invalid("Xwayland exited before XFCE"))
                };
            }
        }
        let now = Instant::now();
        if host::stopped() {
            if stopping.is_none() {
                keyboard.stop();
                signal(session.id());
                stopping = Some(now + Duration::from_millis(1200));
            }
            if stopping.is_some_and(|d| now >= d) {
                return Ok(());
            }
        } else {
            keyboard.poll_input(now);
            if admins.len() < 4 {
                match listener.accept() {
                    Ok((stream, _)) => match admin::dispatch(stream, language) {
                        Ok(pid) => admins.push(pid),
                        Err(e) => eprintln!("Cannot start package operation: {e}"),
                    },
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let mut pfds = [
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0,
            },
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0,
            },
        ];
        let mut count = 1usize;
        if let Some(fd) = keyboard.sock_fd() {
            pfds[count] = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            count += 1;
        }
        if let Some(fd) = keyboard.write_fd() {
            pfds[count] = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            count += 1;
        }
        unsafe { libc::poll(pfds.as_mut_ptr(), count as libc::nfds_t, 60) };
    }
}
