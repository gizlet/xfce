//! Interactive package management inside the private Debian root. Only the
//! container init listens, after pivot_root and descriptor cleanup. No host
//! broker, host setuid bit or shared socket is involved.
use crate::{contract::*, host};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const SOCKET: &str = "/run/gizlet/admin.sock";
const MAX_REQUEST: usize = 16384;
const FDS: usize = 3 * std::mem::size_of::<i32>();

pub fn listen() -> io::Result<UnixListener> {
    if unsafe { libc::getpid() } != 1 || unsafe { libc::geteuid() } != 0 {
        return Err(invalid("Desktop init required"));
    }
    let listener = UnixListener::bind(SOCKET)?;
    let path = c"/run/gizlet/admin.sock";
    super::mounts::checked(unsafe { libc::chown(path.as_ptr(), 0, LOGIN) })?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o660))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Pass the terminal's actual descriptors so package confirmation prompts and
/// control-C work as in a local terminal. The data message has a single byte.
fn transfer(stream: &UnixStream, send: bool) -> io::Result<Option<[OwnedFd; 3]>> {
    let mut data = b'G';
    let mut iov = libc::iovec {
        iov_base: (&mut data as *mut u8).cast(),
        iov_len: 1,
    };
    let mut buf = [0usize; 16];
    // SAFETY: the control buffer is aligned and larger than the single SCM_RIGHTS
    // message on arm64. recvmsg sets CLOEXEC on all received descriptors.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        let space = libc::CMSG_SPACE(FDS as u32) as usize;
        assert!(space <= std::mem::size_of_val(&buf));
        msg.msg_control = buf.as_mut_ptr().cast();
        msg.msg_controllen = space as _;
        let length = libc::CMSG_LEN(FDS as u32) as usize;
        if send {
            let header = libc::CMSG_FIRSTHDR(&msg);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = length as _;
            std::ptr::copy_nonoverlapping(
                [0i32, 1, 2].as_ptr().cast::<u8>(),
                libc::CMSG_DATA(header),
                FDS,
            );
            if libc::sendmsg(stream.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) != 1 {
                return Err(io::Error::last_os_error());
            }
            return Ok(None);
        }
        if libc::recvmsg(stream.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) != 1 {
            return Err(invalid("Missing terminal"));
        }
        let header = libc::CMSG_FIRSTHDR(&msg);
        if data != b'G'
            || msg.msg_flags & libc::MSG_CTRUNC != 0
            || header.is_null()
            || (*header).cmsg_level != libc::SOL_SOCKET
            || (*header).cmsg_type != libc::SCM_RIGHTS
            || (*header).cmsg_len as usize != length
        {
            return Err(invalid("Invalid terminal"));
        }
        let fds = libc::CMSG_DATA(header).cast::<i32>();
        Ok(Some(std::array::from_fn(|i| {
            OwnedFd::from_raw_fd(*fds.add(i))
        })))
    }
}

fn program(args: &[String]) -> io::Result<&'static str> {
    match args.first().map(String::as_str) {
        Some("apt") => Ok("/usr/bin/apt"),
        Some("apt-get") => Ok("/usr/bin/apt-get"),
        Some("dpkg") => Ok("/usr/bin/dpkg"),
        Some("shell") if args.len() == 1 => Ok("/bin/bash"),
        _ => Err(invalid(
            "Usage: gizlet-admin apt|apt-get|dpkg [ARGS...] or gizlet-admin shell",
        )),
    }
}

pub fn client(raw: Vec<OsString>) -> io::Result<i32> {
    let args = raw
        .into_iter()
        .map(|s| {
            s.into_string()
                .map_err(|_| invalid("Expected UTF-8 arguments"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    program(&args)?;
    let msg = serde_json::to_vec(&(args, std::env::current_dir()?))?;
    if msg.len() > MAX_REQUEST {
        return Err(invalid("Too many arguments"));
    }
    let mut stream = UnixStream::connect(SOCKET)?;
    transfer(&stream, true)?;
    stream.write_all(&(msg.len() as u32).to_be_bytes())?;
    stream.write_all(&msg)?;
    let mut code = [0; 4];
    stream.read_exact(&mut code)?;
    Ok(i32::from_be_bytes(code))
}

fn handle(stream: &mut UnixStream, language: &str) -> io::Result<i32> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut creds = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    super::mounts::checked(unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            creds.as_mut_ptr().cast(),
            &mut len,
        )
    })?;
    if len as usize != std::mem::size_of::<libc::ucred>()
        || unsafe { creds.assume_init() }.uid != LOGIN
    {
        return Err(invalid("Desktop user required"));
    }
    let [stdin, stdout, stderr] =
        transfer(stream, false)?.ok_or_else(|| invalid("Missing descriptors"))?;
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let len = u32::from_be_bytes(size) as usize;
    if !(2..=MAX_REQUEST).contains(&len) {
        return Err(invalid("Invalid request size"));
    }
    let mut buf = vec![0; len];
    stream.read_exact(&mut buf)?;
    let (args, cwd): (Vec<String>, std::path::PathBuf) = serde_json::from_slice(&buf)?;
    let exe = program(&args)?;
    if !cwd.is_absolute() {
        return Err(invalid("Invalid working directory"));
    }
    if args.iter().any(|s| {
        matches!(
            s.as_str(),
            "update"
                | "install"
                | "full-upgrade"
                | "upgrade"
                | "dist-upgrade"
                | "--install"
                | "-i"
                | "--unpack"
        )
    }) && host::free_bytes(Path::new("/"))? < HEADROOM
    {
        let mut output = fs::File::from(stderr);
        writeln!(
            output,
            "Gizlet Desktop: free more storage first / 空间不足，请先清理存储。"
        )?;
        return Ok(100);
    }
    let status = Command::new(exe)
        .args(&args[1..])
        .current_dir(cwd)
        .env_clear()
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .env("HOME", "/root")
        .env("USER", "root")
        .env("LANG", language)
        .env("TERM", "xterm-256color")
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .status()?;
    Ok(status.code().unwrap_or(1))
}

/// Called by the single-threaded namespace init. A slow package download must
/// never block session cleanup or child reaping.
pub fn dispatch(mut stream: UnixStream, language: &str) -> io::Result<libc::pid_t> {
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        let code = handle(&mut stream, language).unwrap_or_else(|err| {
            eprintln!("Desktop package manager: {err}");
            1
        });
        let _ = stream.write_all(&code.to_be_bytes());
        unsafe { libc::_exit(0) };
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_guest_tools() {
        assert!(program(&[]).is_err());
        assert!(program(&["/bin/sh".into()]).is_err());
        assert!(program(&["shell".into(), "-c".into()]).is_err());
        assert_eq!(
            program(&["apt-get".into(), "update".into()]).unwrap(),
            "/usr/bin/apt-get"
        );
    }
    #[test]
    fn terminal_descriptors_roundtrip() {
        let (a, b) = UnixStream::pair().unwrap();
        transfer(&a, true).unwrap();
        let fds = transfer(&b, false).unwrap().unwrap();
        for fd in fds {
            assert!(fd.as_raw_fd() >= 3);
            assert_eq!(
                unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
                libc::FD_CLOEXEC
            );
        }
    }
}
