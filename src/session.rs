//! PID 1 inside Debian. Weston runs as the original, unprivileged app user
//! outside the container. Only the private X server sees its Wayland socket.
use crate::{admin, contract::*, host, mounts::checked};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const XAUTH: &str = "/run/user/1000/Xauthority";
const RUNTIME: &str = "/run/user/1000";
const USER_HOME: &str = "/home/gizlet";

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
    // An optional diagnostic, asynchronously reaped like other short-lived clients.
    if Path::new("/usr/bin/glxinfo").is_file() {
        if let Err(e) = login("/usr/bin/glxinfo", language)
            .arg("-B")
            .env("DISPLAY", &display)
            .spawn()
        {
            eprintln!("GLX probe: {e}");
        }
    }
    listener.set_nonblocking(true)?;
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
            if pid as u32 == session.id() {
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
                signal(session.id());
                return if host::stopped() {
                    Ok(())
                } else {
                    Err(invalid("Xwayland exited before XFCE"))
                };
            }
        }
        if host::stopped() {
            if stopping.is_none() {
                signal(session.id());
                stopping = Some(Instant::now() + Duration::from_millis(1200));
            }
            if stopping.is_some_and(|d| Instant::now() >= d) {
                return Ok(());
            }
        } else if admins.len() < 4 {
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
        thread::sleep(Duration::from_millis(60));
    }
}
