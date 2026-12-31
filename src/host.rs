use crate::{contract::*, mounts, session};
use std::env;
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stopping(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn signals() -> io::Result<()> {
    for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        // The handler only writes a lock-free flag. No signal is blocked across exec.
        if unsafe { libc::signal(sig, stopping as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    if unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}
fn read_metric(name: &str) -> io::Result<u64> {
    fs::read_to_string(format!("/sys/fs/cgroup{GROUP}/{name}"))?
        .trim()
        .parse()
        .map_err(|_| invalid("Missing finite cgroup value"))
}

pub fn verify() -> io::Result<Limits> {
    let scope = format!("/sys/fs/cgroup{GROUP}");
    if env::var("GIZLET_APP_ID").as_deref() != Ok(APP)
        || env::var("GIZLET_DESKTOP_GUARD").as_deref() != Ok("1")
        || env::var("GIZLET_DESKTOP_CGROUP").as_deref() != Ok(&scope)
        || !(20000..=59999).contains(&unsafe { libc::geteuid() })
        || unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) } != 1
    {
        return Err(invalid(
            "Update Gizlet OS to a release with desktop protection / 请更新至支持桌面保护的质子 OS",
        ));
    }
    let limits = Limits {
        high: read_metric("memory.high")?,
        max: read_metric("memory.max")?,
        swap: read_metric("memory.swap.max")?,
        tasks: read_metric("pids.max")?,
    };
    limits.check(&fs::read_to_string("/proc/self/cgroup")?)
}

fn variable(key: &str) -> io::Result<PathBuf> {
    let v = env::var_os(key)
        .map(PathBuf::from)
        .ok_or_else(|| invalid(&format!("Missing {key}")))?;
    if !v.is_absolute() || !fs::symlink_metadata(&v)?.is_dir() {
        return Err(invalid(&format!("Invalid {key}")));
    }
    Ok(v)
}

pub struct Paths {
    pub save: PathBuf,
    pub shared: PathBuf,
    pub lower: PathBuf,
    pub rt: PathBuf,
    pub weston: PathBuf,
    pub run: PathBuf,
    pub socket: PathBuf,
    pub ipc: PathBuf,
    pub key: String,
    pub language: &'static str,
}

fn namespace_fd() -> io::Result<File> {
    let fd = env::var("GIZLET_DESKTOP_USERNS_FD")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .filter(|n| *n >= 3)
        .ok_or_else(|| invalid("Desktop user namespace was not supplied by Gizlet OS"))?;
    // The namespace handle must not reach Weston, controller helpers or guest programs.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the launcher transferred ownership of this fd through exec.
    let handle = unsafe { File::from_raw_fd(fd) };
    if !fs::read_link(format!("/proc/self/fd/{fd}"))?
        .as_os_str()
        .as_bytes()
        .starts_with(b"user:[")
    {
        return Err(invalid("Invalid desktop namespace descriptor"));
    }
    env::remove_var("GIZLET_DESKTOP_USERNS_FD");
    Ok(handle)
}

pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let c = CString::new(path.as_os_str().as_bytes())?;
    let mut st = std::mem::MaybeUninit::uninit();
    // SAFETY: statvfs fills the structure on success.
    if unsafe { libc::statvfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let st = unsafe { st.assume_init() };
    Ok(st.f_bavail.saturating_mul(st.f_frsize))
}

struct RuntimeDir(PathBuf);
impl RuntimeDir {
    fn create() -> io::Result<Self> {
        let mut template = b"/tmp/gizlet-xfce-XXXXXX\0".to_vec();
        // SAFETY: mkdtemp modifies only the six trailing Xs in this writable C string.
        let p = unsafe { libc::mkdtemp(template.as_mut_ptr().cast()) };
        if p.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(PathBuf::from(std::ffi::OsStr::from_bytes(
            unsafe { CStr::from_ptr(p) }.to_bytes(),
        ))))
    }
}
impl Drop for RuntimeDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn metrics(ipc: &Path, limits: Limits) -> io::Result<()> {
    let current = read_metric("memory.current")?;
    let pressure_path = env::var_os("GIZLET_DESKTOP_PRESSURE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/gizlet/desktop-pressure"));
    let signal = fs::read_to_string(pressure_path).unwrap_or_default();
    let pressure = match signal.trim() {
        "exiting" => "exiting",
        "reclaimed" => "reclaimed",
        "high" => "high",
        _ if current >= limits.high => "high",
        _ => "normal",
    };
    for (name, body) in [
        (
            "metrics",
            format!("{current} {} {}\n", limits.high, limits.max),
        ),
        ("pressure", format!("{pressure}\n")),
    ] {
        let new = ipc.join(format!(".{name}.new"));
        fs::write(&new, body)?;
        fs::rename(new, ipc.join(name))?;
    }
    Ok(())
}

struct Weston {
    script: PathBuf,
    runtime: PathBuf,
}
impl Weston {
    fn command(&self) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg(&self.script)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("WESTON_DISABLE_XWAYLAND", "1")
            .env("CRUSTY_SHOW_CURSOR", "1")
            .env("XCURSOR_SIZE", "20")
            .env("MALLOC_ARENA_MAX", "2")
            .env("WESTONWRAP_HEADLESS_FALLBACK", "0")
            .env_remove("WESTONWRAP_STATE_DIR")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY");
        cmd
    }
    fn start(&self) -> io::Result<(PathBuf, File)> {
        let mut cmd = self.command();
        // Use the documented detached mode. The wrapper also owns the final
        // cleanup so that Weston can give DRM back before the Launcher returns.
        let mut wrapper = cmd.args(["drm", "gl", "kiosk", "system"]).spawn()?;
        let logdir = self
            .runtime
            .join(format!("westonwrap/session-{}", wrapper.id()));
        if !wrapper.wait()?.success() {
            return Err(invalid("Weston DRM startup failed"));
        }
        let log = fs::read_to_string(logdir.join("weston.log"))?;
        for line in log
            .lines()
            .filter(|s| s.contains("GL renderer") || s.contains("EGL vendor"))
        {
            eprintln!("Weston {line}");
        }
        if log.contains("headless-backend.so") {
            return Err(invalid("No physical display available"));
        }
        let name = fs::read_to_string(logdir.join("socket.name"))?;
        if name.trim() != format!("wayland-w{}", wrapper.id()) {
            return Err(invalid("Unexpected Weston socket"));
        }
        let socket = self.runtime.join(name.trim());
        if !fs::symlink_metadata(&socket)?.file_type().is_socket() {
            return Err(invalid("Weston socket unavailable"));
        }
        let pid = fs::read_to_string(logdir.join("weston.pid"))?
            .trim()
            .parse::<i32>()
            .map_err(|_| invalid("Invalid Weston process"))?;
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((socket, unsafe { File::from_raw_fd(fd as i32) }))
    }
}
impl Drop for Weston {
    fn drop(&mut self) {
        let _ = self.command().arg("cleanup").status();
    }
}

// The host signals every member of the scope. After a stop request the
// controller and Weston can disappear before the guest init has been reaped.
// Keep the first failure that actually initiated a shutdown.
fn record_failure(failure: &mut Option<io::Error>, error: io::Error, stopping: bool) {
    if !stopping && failure.is_none() {
        *failure = Some(error);
    }
}

fn supervise(
    paths: &Paths,
    handle: File,
    weston: &File,
    pad: &mut Child,
    limits: Limits,
) -> io::Result<()> {
    // The only thread is the desktop supervisor. No guest code is run before
    // the private mounts and PID namespace are ready.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        let result = mounts::enter(handle, paths, session::run);
        let code = match result {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Debian session: {e}");
                1
            }
        };
        unsafe { libc::_exit(code) }
    }
    drop(handle);
    let mut dead = libc::pollfd {
        fd: weston.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut deadline = Instant::now();
    let mut stopping_at = None;
    let mut failure = None;
    loop {
        let mut status = 0;
        let done = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if done == pid {
            if let Some(err) = failure {
                return Err(err);
            }
            return if stopped() || (libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0) {
                Ok(())
            } else {
                Err(invalid("Desktop exited unexpectedly"))
            };
        }
        if done < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(io::Error::last_os_error());
        }
        let now = Instant::now();
        if now >= deadline && stopping_at.is_none() && !stopped() {
            deadline = now + Duration::from_millis(500);
            if let Err(err) = metrics(&paths.ipc, limits) {
                record_failure(&mut failure, err, stopped());
            }
            if !matches!(pad.try_wait(), Ok(None)) {
                record_failure(
                    &mut failure,
                    invalid("Controller service stopped"),
                    stopped(),
                );
            }
        }
        if stopping_at.is_none() && (stopped() || failure.is_some()) {
            unsafe { libc::kill(pid, libc::SIGTERM) };
            stopping_at = Some(now + Duration::from_millis(1900));
        }
        if stopping_at.is_some_and(|t| now >= t) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        if unsafe { libc::poll(&mut dead, 1, 75) } > 0 {
            record_failure(&mut failure, invalid("Weston disappeared"), stopped());
            dead.fd = -1;
        }
    }
}

pub fn start() -> io::Result<()> {
    let limits = verify()?;
    let handle = namespace_fd()?;
    signals()?;
    let lower = variable("GIZLET_ROOTFS")?;
    let save = variable("GIZLET_SAVE_DIR")?;
    let shared = variable("GIZLET_SHARED_DIR")?;
    let rt = variable("GIZLET_RUNTIME_1")?;
    let weston = weston_path(&env::var("GIZLET_RUNTIMES_JSON").unwrap_or_default())?;
    if fs::metadata(&lower)?.uid() != BASE || fs::metadata(&lower)?.gid() != BASE {
        return Err(invalid("Incompatible Debian root image"));
    }
    let key = base_key(&lower)?;
    let home = save.join(".home");
    ensure_dir(&home)?;
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700))?;
    if !home.join(".gizlet-reset-request").exists() && free_bytes(&save)? < HEADROOM {
        return Err(invalid("Insufficient space for system updates and saves"));
    }
    env::set_var("HOME", &home);
    let runtime = RuntimeDir::create()?;
    let ipc = runtime.0.join("ipc");
    fs::create_dir(&ipc)?;
    metrics(&ipc, limits)?;
    let compositor = Weston {
        script: weston.join("westonwrap.sh"),
        runtime: runtime.0.clone(),
    };
    let (socket, weston_pid) = compositor
        .start()
        .map_err(|e| io::Error::new(e.kind(), format!("weston: {e}")))?;
    let mut pad = Command::new(env::current_exe()?)
        .arg("--pad")
        .env("GIZLET_XFCE_IPC", &ipc)
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("controller: {e}")))?;
    let language = if env::var("GIZLET_LANG")
        .unwrap_or_default()
        .starts_with("zh")
    {
        "zh_CN.UTF-8"
    } else {
        "en_US.UTF-8"
    };
    let paths = Paths {
        save,
        shared,
        lower,
        rt,
        weston,
        run: runtime.0.clone(),
        socket,
        ipc,
        key,
        language,
    };
    let result = supervise(&paths, handle, &weston_pid, &mut pad, limits);
    let _ = pad.kill();
    let _ = pad.wait();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_stop_allows_helpers_to_exit_before_guest_init() {
        let mut failure = None;
        record_failure(&mut failure, invalid("Controller service stopped"), true);
        record_failure(&mut failure, invalid("Weston disappeared"), true);
        assert!(failure.is_none());
    }

    #[test]
    fn unexpected_helper_failure_survives_later_cleanup() {
        for first in ["Controller service stopped", "Weston disappeared"] {
            let mut failure = None;
            record_failure(&mut failure, invalid(first), false);
            record_failure(&mut failure, invalid("another exit"), false);
            record_failure(&mut failure, invalid("host stop"), true);
            assert_eq!(failure.unwrap().to_string(), first);
        }
    }
}
