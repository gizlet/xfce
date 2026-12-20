//! Test-only helper for scripts/guest-smoke.sh. Cargo never includes this in a
//! release. Exercise the real guest assembly and login package socket in an
//! isolated, non-initial user namespace with no network, seat or app grants.
#![allow(dead_code)]
#[cfg(not(target_os = "linux"))]
fn main() {}
#[cfg(target_os = "linux")]
#[path = "../src/admin.rs"]
mod admin;
#[cfg(target_os = "linux")]
#[path = "../src/contract.rs"]
mod contract;
#[cfg(target_os = "linux")]
#[path = "../src/host.rs"]
mod host;
#[cfg(target_os = "linux")]
#[path = "../src/mounts.rs"]
mod mounts;
#[cfg(target_os = "linux")]
#[path = "../src/session.rs"]
mod session;
#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    probe::run()
}
#[cfg(target_os = "linux")]
mod probe {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::{env, fs, io, os::unix::process::CommandExt, process::Command};
    fn drop_user(id: u32) -> io::Result<()> {
        unsafe {
            // The TF1 filesystem uses a host supplementary GID, separate from
            // the app's own login GID. Neither maps to guest root.
            let groups: [libc::gid_t; 1] = [1000];
            mounts::checked(libc::setgroups(groups.len(), groups.as_ptr()))?;
            mounts::checked(libc::setresgid(id, id, id))?;
            mounts::checked(libc::setresuid(id, id, id))?;
            mounts::checked(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))
        }
    }
    fn allocate(id: u32) -> io::Result<fs::File> {
        let (mut a, mut b) = UnixStream::pair()?;
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            drop(a);
            drop_user(id)?;
            mounts::checked(unsafe { libc::unshare(libc::CLONE_NEWUSER) })?;
            b.write_all(b"U")?;
            b.read_exact(&mut [0])?;
            unsafe { libc::_exit(0) }
        }
        drop(b);
        a.read_exact(&mut [0])?;
        for table in ["uid_map", "gid_map"] {
            fs::write(
                format!("/proc/{pid}/{table}"),
                format!("0 1048576 1000\n1000 {id} 1\n1001 1049577 64535\n"),
            )?;
        }
        let ns = fs::File::open(format!("/proc/{pid}/ns/user"))?;
        a.write_all(b"X")?;
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        Ok(ns)
    }
    fn guest(_: &str) -> io::Result<()> {
        println!("Inside Debian, PID {} UID {}", std::process::id(), unsafe {
            libc::getuid()
        });
        assert_eq!(unsafe { libc::getpid() }, 1);
        assert_eq!(unsafe { libc::getuid() }, 0);
        let listener = admin::listen()?;
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .env("LANG", "C")
            .env("HOME", "/home/gizlet")
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .current_dir("/home/gizlet");
        unsafe {
            cmd.pre_exec(|| {
                mounts::checked(libc::setgid(1000))?;
                mounts::checked(libc::setuid(1000))
            })
        };
        let mode = env::args().nth(1).unwrap_or_default();
        cmd.env("PROBE_MODE", mode);
        let checks = r#"
            id
            test "$(id -u)" = 1000
            test -w "$HOME"
            test -r /run/gizlet/metrics
            test -x /usr/local/bin/gizlet-admin
            test ! -e /mnt/fixture
            test ! -e /sys/fs/cgroup/cgroup.procs || test ! -w /sys/fs/cgroup/cgroup.procs
            if test "$PROBE_MODE" = --sharing; then
                test "$(cat "$HOME/from-login")" = saved
                for name in Desktop Documents Downloads Pictures Music Videos; do
                    printf 'exchange' >"$HOME/$name/sample"
                    test "$(cat "/media/shared/$name/sample")" = exchange
                done
                test ! -e /media/shared/from-login
                printf '%s\n' 'printf local > /etc/desktop-reset-probe' | gizlet-admin shell
                test "$(cat /etc/desktop-reset-probe)" = local
                printf 'RESET\n' >"$HOME/.gizlet-reset-request"
            elif test "$PROBE_MODE" = --after-reset; then
                test ! -e "$HOME/.gizlet-reset-request"
                test ! -e /etc/desktop-reset-probe
                test ! -e /usr/bin/less
                test "$(cat "$HOME/from-login")" = saved
                test "$(cat "$HOME/Documents/sample")" = exchange
                echo 'Debian reset preserved personal and shared files'
            elif test -f "$HOME/from-login"; then
                test -x /usr/bin/less
                less --version | head -1
                gizlet-admin apt-get -y remove less
                test ! -e /usr/bin/less
            else
                printf saved >"$HOME/from-login"
                gizlet-admin apt-get -y install /media/shared/less.deb
                test -x /usr/bin/less
            fi
            echo 'login can use APT'
        "#;
        let mut proc = cmd.args(["-ec", checks]).spawn()?;
        loop {
            if let Some(s) = proc.try_wait()? {
                if !s.success() {
                    return Err(io::Error::other("login test failed"));
                }
                return Ok(());
            }
            if let Ok((stream, _)) = listener.accept() {
                let pid = admin::dispatch(stream, "C")?;
                unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    pub fn run() -> io::Result<()> {
        if Path::new(&env::args().next().unwrap())
            .file_name()
            .is_some_and(|p| p == "gizlet-admin")
        {
            std::process::exit(admin::client(env::args_os().skip(1).collect())?);
        }
        let id = 20233;
        assert_eq!(unsafe { libc::getuid() }, 0);
        assert_eq!(
            fs::read_to_string("/proc/self/uid_map")?
                .split_whitespace()
                .collect::<Vec<_>>(),
            ["0", "524288", "1200000"]
        );
        let handle = allocate(id)?;
        println!("Allocated test namespace fd {}", handle.as_raw_fd());
        drop_user(id)?;
        let run = PathBuf::from("/mnt/fixture");
        let lower = run.join("lower");
        let ipc = run.join("ipc");
        let key = contract::base_key(&lower)?;
        let paths = host::Paths {
            run: run.join("run"),
            save: run.join("save"),
            shared: match env::args().nth(1).as_deref() {
                Some("--sharing" | "--after-reset" | "--graphical") => {
                    PathBuf::from("/media/tf1/shared/io.gizlet.xfce")
                }
                _ => run.join("shared"),
            },
            socket: run.join("wayland"),
            rt: run.join("rt"),
            weston: run.join("west"),
            ipc,
            key,
            language: "en_US.UTF-8",
            lower,
        };
        host::signals()?;
        if env::args().nth(1).as_deref() == Some("--graphical") {
            mounts::enter(handle, &paths, session::run)
        } else {
            mounts::enter(handle, &paths, guest)
        }
    }
}
