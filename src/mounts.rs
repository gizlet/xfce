//! Assemble only the container's mounts. The namespace is provided by the
//! host for this session. No privileged helper, sudo or block devices here.
use crate::{
    contract::*,
    host::{self, Paths},
};
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use std::time::{Duration, Instant};
use std::{env, thread};

pub fn checked(ret: libc::c_int) -> io::Result<()> {
    if ret == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn cpath(p: &Path) -> io::Result<CString> {
    Ok(CString::new(p.as_os_str().as_bytes())?)
}
fn mount(
    src: &Path,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    opts: &str,
) -> io::Result<()> {
    let s = cpath(src)?;
    let t = cpath(target)?;
    let k = CString::new(kind)?;
    let o = CString::new(opts)?;
    // SAFETY: C strings remain valid until the syscall has returned.
    checked(unsafe { libc::mount(s.as_ptr(), t.as_ptr(), k.as_ptr(), flags, o.as_ptr().cast()) })
        .map_err(|e| {
            io::Error::other(format!(
                "mount {} on {}: {e}",
                src.display(),
                target.display()
            ))
        })
}
fn special(kind: &str, target: &Path, flags: libc::c_ulong, opts: &str) -> io::Result<()> {
    mount(Path::new(kind), target, kind, flags, opts)
}
fn incoming(target: &Path) -> io::Result<()> {
    mount(
        Path::new("none"),
        target,
        "",
        libc::MS_SLAVE | libc::MS_REC,
        "",
    )
}
fn bind(src: &Path, target: &Path) -> io::Result<()> {
    mount(src, target, "", libc::MS_BIND | libc::MS_REC, "")
}

#[repr(C)]
struct MountAttr {
    attr_set: u64,
    attr_clr: u64,
    propagation: u64,
    userns_fd: u64,
}
fn bind_ro(src: &Path, target: &Path, extra: u64) -> io::Result<()> {
    bind(src, target)?;
    let target = cpath(target)?;
    // Add restrictions without clearing the host's locked mount flags, also
    // on any submounts. mount_setattr and AT_RECURSIVE are supported on card.
    let attr = MountAttr {
        attr_set: 1 | 2 | extra,
        attr_clr: 0,
        propagation: 0,
        userns_fd: 0,
    };
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            target.as_ptr(),
            0x8000u32,
            &attr as *const MountAttr,
            std::mem::size_of::<MountAttr>(),
        )
    };
    if result < 0 {
        return Err(io::Error::other(format!(
            "protect {target:?}: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(())
}
const NODEV: u64 = 4;
const NOEXEC: u64 = 8;
const SAFE: libc::c_ulong = libc::MS_NOSUID | libc::MS_NODEV;

fn dir(path: &Path, mode: u32, owner: u32) -> io::Result<()> {
    ensure_dir(path)?;
    checked(unsafe { libc::chown(cpath(path)?.as_ptr(), owner, owner) })?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}
fn target(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(()),
        Ok(_) => Err(invalid("Unexpected mount target")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => File::create_new(path).map(drop),
        Err(e) => Err(e),
    }
}
fn file_bind(src: &Path, dst: &Path, flags: u64) -> io::Result<()> {
    target(dst)?;
    bind_ro(src, dst, flags)
}
fn entropy<const N: usize>() -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

fn verify_map(source: &str, app: u32) -> io::Result<()> {
    let mut entries = Vec::new();
    for line in source.lines() {
        let row = line
            .split_whitespace()
            .map(|n| n.parse::<u32>().map_err(|_| invalid("Invalid ID")))
            .collect::<io::Result<Vec<_>>>()?;
        entries.push(row);
    }
    entries.sort();
    if entries
        != [
            vec![0, BASE, LOGIN],
            vec![LOGIN, app, 1],
            vec![LOGIN + 1, BASE + LOGIN + 1, 65536 - LOGIN - 1],
        ]
    {
        return Err(invalid("Unexpected desktop UID/GID delegation"));
    }
    Ok(())
}

/// Run the guest in a new PID namespace so killing/releasing PID 1 always
/// tears down the private D-Bus session and all of its descendants.
pub fn enter(ns: File, p: &Paths, run: fn(&str) -> io::Result<()>) -> io::Result<()> {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    checked(unsafe { libc::setns(ns.as_raw_fd(), libc::CLONE_NEWUSER) })?;
    drop(ns);
    verify_map(&fs::read_to_string("/proc/self/uid_map")?, uid)?;
    verify_map(&fs::read_to_string("/proc/self/gid_map")?, gid)?;
    if fs::read_to_string("/proc/self/setgroups")?.trim() != "allow" {
        return Err(invalid("Package manager needs multiple mapped groups"));
    }
    // Host hardware groups are supplementary and are retained for the login.
    checked(unsafe { libc::setresgid(0, 0, 0) })?;
    checked(unsafe { libc::setresuid(0, 0, 0) })?;
    checked(unsafe {
        libc::unshare(
            libc::CLONE_NEWNS | libc::CLONE_NEWPID | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS,
        )
    })?;
    incoming(Path::new("/"))?;
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        checked(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) })?;
        checked(unsafe { libc::sethostname(b"gizlet".as_ptr().cast(), 6) })?;
        assemble(p)?;
        return run(p.language);
    }
    let mut deadline = None;
    loop {
        let mut status = 0;
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if waited == pid {
            return if host::stopped() || (libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0)
            {
                Ok(())
            } else {
                Err(invalid("Debian session stopped"))
            };
        }
        if waited < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(io::Error::last_os_error());
        }
        if host::stopped() && deadline.is_none() {
            unsafe { libc::kill(pid, libc::SIGTERM) };
            deadline = Some(Instant::now() + Duration::from_millis(1500));
        }
        if deadline.is_some_and(|t| Instant::now() >= t) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        thread::sleep(Duration::from_millis(60));
    }
}

fn media(p: &Paths, view: &Path) -> io::Result<()> {
    let media = view.join("media");
    let volumes = env::var_os("GIZLET_DESKTOP_MEDIA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/gizlet/desktop-media"));
    if volumes.is_dir() {
        bind(&volumes, &media)?;
        incoming(&media)?;
    } else {
        special("tmpfs", &media, SAFE | libc::MS_NOEXEC, "mode=0755,size=1m")?;
        fs::create_dir(media.join("shared"))?;
    }
    let shared = media.join("shared");
    if !fs::symlink_metadata(&shared)?.is_dir() {
        return Err(invalid("Invalid shared mount point"));
    }
    bind(&p.shared, &shared)?;
    let login = view.join("home/gizlet");
    bind(&p.save.join(".home"), &login)?;
    for leaf in [
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
    ] {
        let dir = login.join(leaf);
        // Leave existing personal folders intact and visible on older cards.
        if fs::symlink_metadata(&dir).is_ok()
            && (!fs::symlink_metadata(&dir)?.is_dir() || fs::read_dir(&dir)?.next().is_some())
        {
            continue;
        }
        if !dir.exists() {
            self::dir(&dir, 0o700, LOGIN)?;
        }
        if p.shared.starts_with("/media/tf1/shared") {
            let external = shared.join(leaf);
            ensure_dir(&external)?;
            bind(&external, &dir)?;
        }
    }
    Ok(())
}

fn devices(view: &Path) -> io::Result<()> {
    let dev = view.join("dev");
    special(
        "tmpfs",
        &dev,
        libc::MS_NOSUID | libc::MS_NOEXEC,
        "mode=0755,size=2m",
    )?;
    for name in ["null", "zero", "full", "random", "urandom", "tty"] {
        let node = dev.join(name);
        target(&node)?;
        bind(&Path::new("/dev").join(name), &node)?;
    }
    let pts = dev.join("pts");
    fs::create_dir(&pts)?;
    special(
        "devpts",
        &pts,
        libc::MS_NOSUID | libc::MS_NOEXEC,
        "newinstance,ptmxmode=0666,mode=0620,gid=5",
    )?;
    for (src, dst) in [
        ("pts/ptmx", "ptmx"),
        ("/proc/self/fd", "fd"),
        ("/proc/self/fd/0", "stdin"),
        ("/proc/self/fd/1", "stdout"),
        ("/proc/self/fd/2", "stderr"),
    ] {
        std::os::unix::fs::symlink(src, dev.join(dst))?;
    }
    fs::create_dir(dev.join("shm"))?;
    special("tmpfs", &dev.join("shm"), SAFE, "mode=1777,size=96m")?;
    let dri = dev.join("dri");
    fs::create_dir(&dri)?;
    for e in fs::read_dir("/dev/dri")? {
        let e = e?;
        let name = e.file_name();
        if name.as_bytes().starts_with(b"renderD") {
            let node = dri.join(name);
            target(&node)?;
            bind(&e.path(), &node)?;
        }
    }
    Ok(())
}

fn runtime(p: &Paths, view: &Path) -> io::Result<()> {
    let run = view.join("run");
    special("tmpfs", &run, SAFE, "mode=0755,size=24m")?;
    let ipc = run.join("gizlet");
    fs::create_dir(&ipc)?;
    fs::create_dir(ipc.join("desktop"))?;
    bind_ro(&p.ipc, &ipc.join("desktop"), NODEV | NOEXEC)?;
    for name in ["pressure", "metrics"] {
        std::os::unix::fs::symlink(format!("desktop/{name}"), ipc.join(name))?;
    }
    fs::write(ipc.join("reserve"), format!("{HEADROOM}\n"))?;
    fs::create_dir(run.join("user"))?;
    let user = run.join("user/1000");
    dir(&user, 0o700, LOGIN)?;
    file_bind(&p.socket, &user.join("wayland-gizlet"), NODEV | NOEXEC)?;
    for (host, guest) in [(&p.rt, "runtime"), (&p.weston, "weston")] {
        let dst = ipc.join(guest);
        fs::create_dir(&dst)?;
        bind_ro(host, &dst, NODEV)?;
    }
    if let Some(path) = env::var_os("GIZLET_HOST_SOCK") {
        file_bind(Path::new(&path), &ipc.join("volumes.sock"), NODEV | NOEXEC)?;
    }
    let audio = Path::new("/run/pipewire/pipewire-0");
    if audio.exists() {
        fs::create_dir(run.join("pipewire"))?;
        file_bind(audio, &run.join("pipewire/pipewire-0"), NODEV | NOEXEC)?;
    }
    file_bind(
        // Resolve the pathname in this mount namespace. The procfs magic link
        // itself can refer to the executable's original, pre-unshare mount.
        &env::current_exe()?,
        &view.join("usr/local/bin/gizlet-admin"),
        NODEV,
    )?;
    let mid = entropy::<16>()?
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect::<String>();
    let resolv = resolve_host_resolv_conf(Path::new("/etc/resolv.conf"))?;
    let etc = view.join("etc");
    for (name, data) in [("machine-id", format!("{mid}\n")), ("resolv.conf", resolv)] {
        let file = ipc.join(name);
        fs::write(&file, data)?;
        let dst = prepare_etc_bind_target(&etc, name)?;
        file_bind(&file, &dst, NODEV | NOEXEC)?;
    }
    Ok(())
}

fn assemble(p: &Paths) -> io::Result<()> {
    let layer = prepare_layer(&p.save, &p.key)
        .map_err(|e| io::Error::new(e.kind(), format!("overlay layer: {e}")))?;
    if host::free_bytes(&p.save)? < HEADROOM {
        return Err(invalid("Insufficient storage left on the data partition"));
    }
    let view = p.run.join("root");
    ensure_dir(&view)?;
    let parts = [p.lower.as_path(), &layer.join("upper"), &layer.join("work")].map(PathBuf::from);
    for path in &parts {
        if path.to_str().is_none_or(|s| s.contains([',', ':', '\\'])) {
            return Err(invalid("Invalid overlay path"));
        }
    }
    let options = format!(
        "userxattr,lowerdir={},upperdir={},workdir={}",
        parts[0].display(),
        parts[1].display(),
        parts[2].display()
    );
    special("overlay", &view, SAFE, &options)?;
    // All mount targets are directories within the overlay. Reject persisted
    // symlinks, including for intermediate components, before attaching anything.
    for sub in [
        "dev",
        "proc",
        "sys",
        "tmp",
        "run",
        "media",
        "etc",
        "home",
        "home/gizlet",
        "usr",
        "usr/local",
        "usr/local/bin",
    ] {
        if !fs::symlink_metadata(view.join(sub))?.is_dir() {
            return Err(invalid(&format!("Unsafe mount target: {sub}")));
        }
    }
    unsafe { libc::umask(0o022) };
    special("proc", &view.join("proc"), SAFE | libc::MS_NOEXEC, "")?;
    bind_ro(Path::new("/sys"), &view.join("sys"), NODEV | NOEXEC)?;
    special("tmpfs", &view.join("tmp"), SAFE, "size=64m,mode=1777")?;
    dir(&view.join("tmp/.X11-unix"), 0o1777, 0)?;
    devices(&view).map_err(|e| io::Error::new(e.kind(), format!("guest /dev: {e}")))?;
    media(p, &view).map_err(|e| io::Error::new(e.kind(), format!("guest /media: {e}")))?;
    runtime(p, &view).map_err(|e| io::Error::new(e.kind(), format!("guest /run: {e}")))?;
    env::set_current_dir(&view)?;
    let dot: &CStr = c".";
    // pivot_root stacks the old root on top of the new one. Detach that one
    // mount and close inherited descriptors before starting guest processes.
    if unsafe { libc::syscall(libc::SYS_pivot_root, dot.as_ptr(), dot.as_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    checked(unsafe { libc::umount2(dot.as_ptr(), libc::MNT_DETACH) })?;
    env::set_current_dir("/")?;
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mappings_must_cover_packages_but_never_host_root() {
        let ids = "0 1048576 1000\n1000 23000 1\n1001 1049577 64535\n";
        assert!(verify_map(ids, 23000).is_ok());
        assert!(verify_map(ids, 23001).is_err());
        assert!(verify_map(&ids.replace("1048576", "0"), 23000).is_err());
        assert!(verify_map("0 23000 1", 23000).is_err());
    }
}
