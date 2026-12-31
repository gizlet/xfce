//! The host owns these limits. A package must not emulate this contract on an
//! older system or accept a scope that only protects some of its descendants.
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const APP: &str = "io.gizlet.xfce";
pub const GROUP: &str = "/system.slice/gizlet-desktop-io.gizlet.xfce.scope";
pub const MIB: u64 = 1024 * 1024;
pub const HEADROOM: u64 = 256 * MIB;
pub const BASE: u32 = 1048576;
pub const LOGIN: u32 = 1000;
pub const RESOLV_FALLBACK: &str = "nameserver 127.0.0.53\noptions edns0 trust-ad\n";
pub const KEYBOARD_IDLE_SHUTDOWN: Duration = Duration::from_secs(30);
pub const KEYBOARD_STOP_GRACE: Duration = Duration::from_secs(2);

pub fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn weston_path(json: &str) -> io::Result<PathBuf> {
    let deps: serde_json::Value = serde_json::from_str(json)?;
    let dep = deps.as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item["id"] == "io.gizlet.runtime-westonpack")
    });
    let path = dep
        .and_then(|d| d["path"].as_str())
        .map(PathBuf::from)
        .ok_or_else(|| invalid("Install the Westonpack runtime"))?;
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(invalid("Invalid Westonpack path"));
    }
    Ok(path)
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub high: u64,
    pub max: u64,
    pub swap: u64,
    pub tasks: u64,
}

impl Limits {
    pub fn check(self, membership: &str) -> io::Result<Self> {
        if !membership
            .lines()
            .any(|s| s == format!("0::{GROUP}/desktop"))
            || self.high == 0
            || self.high >= self.max
            || self.high > 600 * MIB
            || self.max > 750 * MIB
            || self.swap > 64 * MIB
            || !(1..=384).contains(&self.tasks)
        {
            return Err(invalid("Unsafe or missing desktop resource limits"));
        }
        Ok(self)
    }
}

/// Use the package database, not the build clock, so theme updates can share a
/// writable layer. Never overlay a new distribution with a stale dpkg database.
pub fn base_key(path: &Path) -> io::Result<String> {
    let mut source = File::open(path.join("var/lib/dpkg/status"))?;
    let mut digest = Sha256::new();
    digest.update(b"gizlet-xfce-overlay-v1\0");
    let mut data = [0u8; 32768];
    let mut count = 0;
    loop {
        let n = source.read(&mut data)?;
        if n == 0 {
            break;
        }
        count += n;
        digest.update(&data[..n]);
    }
    if count == 0 {
        return Err(invalid("Missing Debian package database"));
    }
    Ok(format!("{:x}", digest.finalize()))
}

/// Reject links even when the final destination happens to be a directory.
pub fn ensure_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(invalid(&format!("Expected directory: {}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(path),
        Err(e) => Err(e),
    }
}

/// Only the dedicated layer can be reset. Keep the user's home, shared files and
/// layers of previous base images outside the operation; never follow symlinks.
pub fn prepare_layer(save: &Path, key: &str) -> io::Result<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("Invalid base key"));
    }
    let home = save.join(".home");
    ensure_dir(&home)?;
    let overlay = save.join("overlay");
    ensure_dir(&overlay)?;
    let layer = overlay.join(key);
    let reset = home.join(".gizlet-reset-request");
    let trash = overlay.join(".reset-in-progress");
    if fs::symlink_metadata(&trash).is_ok() {
        ensure_dir(&trash)?;
        fs::remove_dir_all(&trash)?;
    }
    match fs::symlink_metadata(&reset) {
        Ok(m) => {
            if !m.is_file() || m.len() > 16 || fs::read_to_string(&reset)?.trim() != "RESET" {
                return Err(invalid("Invalid reset request"));
            }
            if fs::symlink_metadata(&layer).is_ok() {
                ensure_dir(&layer)?;
                fs::rename(&layer, &trash)?;
                File::open(&overlay)?.sync_all()?;
            }
            fs::remove_file(&reset)?;
            File::open(&home)?.sync_all()?;
            if trash.exists() {
                fs::remove_dir_all(&trash)?;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    ensure_dir(&layer)?;
    for leaf in ["upper", "work"] {
        ensure_dir(&layer.join(leaf))?;
    }
    // OverlayFS presents the upper directory's mode as Debian's `/`. The
    // Launcher's 0077 umask (0007 on older systems) would block the login and
    // _apt. Repair only this directory, including existing layers. Its parents
    // stay private and the contents, home and shared files keep their modes.
    let upper = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(layer.join("upper"))?;
    if upper.metadata()?.permissions().mode() & 0o7777 != 0o755 {
        upper.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    Ok(layer)
}

/// Read the host's `/etc/resolv.conf` without failing offline cold boots.
/// When systemd-resolved has not created its runtime stub yet, `/etc/resolv.conf`
/// is a dangling symlink to `stub-resolv.conf`; synthesize the local stub entry
/// so DNS recovers automatically as soon as Wi-Fi connects later.
pub fn resolve_host_resolv_conf(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(data) => Ok(data),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(path)?;
                let is_stub = target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "stub-resolv.conf");
                Ok(if is_stub {
                    RESOLV_FALLBACK.to_string()
                } else {
                    String::new()
                })
            }
            Ok(_) | Err(_) => Ok(String::new()),
        },
        Err(e) => Err(e),
    }
}

/// Prepare a leaf bind target under an already-verified guest `/etc` directory.
/// Replace leaf symlinks (e.g. written by Debian packages into the overlay upper
/// layer) so bind-mounting the host runtime file succeeds deterministically.
pub fn prepare_etc_bind_target(etc_dir: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(invalid("Invalid /etc target name"));
    }
    if !fs::symlink_metadata(etc_dir)?.is_dir() {
        return Err(invalid("Unsafe /etc mount directory"));
    }
    let dst = etc_dir.join(name);
    match fs::symlink_metadata(&dst) {
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::remove_file(&dst)?;
        }
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(invalid(&format!("Unexpected /etc/{name} mount target"))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(dst)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardAction {
    None,
    Spawn(u8),
    Respawn(u8),
    Forward(u8),
    CloseStdin,
    KillChild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyboardPhase {
    Stopped,
    Running {
        visible: bool,
        idle_since: Option<Instant>,
    },
    Stopping {
        since: Instant,
    },
}

/// Pure lifecycle state machine for the lazily spawned on-screen keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardState {
    phase: KeyboardPhase,
}

impl Default for KeyboardState {
    fn default() -> Self {
        Self {
            phase: KeyboardPhase::Stopped,
        }
    }
}

impl KeyboardState {
    pub fn on_byte(&mut self, byte: u8, now: Instant) -> KeyboardAction {
        match byte {
            b'+' => match self.phase {
                KeyboardPhase::Stopped => {
                    self.phase = KeyboardPhase::Running {
                        visible: true,
                        idle_since: None,
                    };
                    KeyboardAction::Spawn(b'+')
                }
                KeyboardPhase::Running { .. } => {
                    self.phase = KeyboardPhase::Running {
                        visible: true,
                        idle_since: None,
                    };
                    KeyboardAction::Forward(b'+')
                }
                KeyboardPhase::Stopping { .. } => {
                    self.phase = KeyboardPhase::Running {
                        visible: true,
                        idle_since: None,
                    };
                    KeyboardAction::Respawn(b'+')
                }
            },
            b'-' => match self.phase {
                KeyboardPhase::Running { .. } => {
                    self.phase = KeyboardPhase::Running {
                        visible: false,
                        idle_since: Some(now),
                    };
                    KeyboardAction::Forward(b'-')
                }
                KeyboardPhase::Stopped | KeyboardPhase::Stopping { .. } => KeyboardAction::None,
            },
            other => match self.phase {
                KeyboardPhase::Running { visible: true, .. } => KeyboardAction::Forward(other),
                _ => KeyboardAction::None,
            },
        }
    }

    pub fn on_tick(&mut self, now: Instant) -> KeyboardAction {
        match self.phase {
            KeyboardPhase::Running {
                visible: false,
                idle_since: Some(since),
            } if now.saturating_duration_since(since) >= KEYBOARD_IDLE_SHUTDOWN => {
                self.phase = KeyboardPhase::Stopping { since: now };
                KeyboardAction::CloseStdin
            }
            KeyboardPhase::Stopping { since }
                if now.saturating_duration_since(since) >= KEYBOARD_STOP_GRACE =>
            {
                KeyboardAction::KillChild
            }
            _ => KeyboardAction::None,
        }
    }

    /// Returns `true` when the child exited unexpectedly while visible so the
    /// bridge drops `keyboard.sock` and lets `pad` leave typing mode cleanly.
    pub fn on_child_exit(&mut self) -> bool {
        let unexpected = matches!(self.phase, KeyboardPhase::Running { visible: true, .. });
        self.phase = KeyboardPhase::Stopped;
        unexpected
    }

    pub fn on_spawn_failed(&mut self) {
        self.phase = KeyboardPhase::Stopped;
    }

    pub fn on_socket_closed(&mut self, now: Instant) -> KeyboardAction {
        match self.phase {
            KeyboardPhase::Running { .. } => {
                self.phase = KeyboardPhase::Running {
                    visible: false,
                    idle_since: Some(now),
                };
                KeyboardAction::Forward(b'-')
            }
            KeyboardPhase::Stopped | KeyboardPhase::Stopping { .. } => KeyboardAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_requires_the_session_group_and_finite_limits() {
        let membership = format!("0::{GROUP}/desktop\n");
        let ok = Limits {
            high: 600 * MIB,
            max: 750 * MIB,
            swap: 0,
            tasks: 384,
        };
        assert!(ok.check(&membership).is_ok());
        assert!(ok.check(&format!("0::{GROUP}")).is_err());
        assert!(ok.check(&format!("0::{GROUP}/desktop-other")).is_err());
        for bad in [
            Limits { high: 0, ..ok },
            Limits {
                max: 751 * MIB,
                ..ok
            },
            Limits { max: ok.high, ..ok },
            Limits { tasks: 385, ..ok },
            Limits {
                swap: u64::MAX,
                ..ok
            },
        ] {
            assert!(bad.check(&membership).is_err());
        }
    }
    #[test]
    fn finds_declared_weston_only() {
        let d = r#"[{"id":"x","path":"/x"},{"id":"io.gizlet.runtime-westonpack","path":"/opt/weston"}]"#;
        assert_eq!(weston_path(d).unwrap(), Path::new("/opt/weston"));
        assert!(weston_path(&d.replace("/opt/weston", "../else")).is_err());
        assert!(weston_path("[]").is_err());
    }
    #[test]
    fn guest_root_is_traversable_without_exposing_the_profile() {
        let save = std::env::temp_dir().join(format!("xfce-private-{}", std::process::id()));
        fs::create_dir(&save).unwrap();
        let key = "a".repeat(64);
        let layer = prepare_layer(&save, &key).unwrap();
        let home = save.join(".home");
        let upper = layer.join("upper");
        let work = layer.join("work");
        let installed = upper.join("installed");
        fs::write(&installed, b"keep").unwrap();
        for path in [&save, &home, &work, &layer] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::set_permissions(&installed, fs::Permissions::from_mode(0o600)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        for old in [0o700, 0o770] {
            fs::set_permissions(&upper, fs::Permissions::from_mode(old)).unwrap();
            prepare_layer(&save, &key).unwrap();
            assert_eq!(mode(&upper), 0o755);
            for path in [&save, &home, &work, &layer] {
                assert_eq!(mode(path), 0o700);
            }
            assert_eq!(mode(&installed), 0o600);
            assert_eq!(fs::read(&installed).unwrap(), b"keep");
        }
        fs::rename(&upper, layer.join("backup")).unwrap();
        std::os::unix::fs::symlink(&home, &upper).unwrap();
        assert!(prepare_layer(&save, &key).is_err());
        assert_eq!(mode(&home), 0o700);
        fs::remove_dir_all(save).unwrap();
    }

    #[test]
    fn reset_only_clears_the_requested_base() {
        use std::os::unix::fs::symlink;
        let save = std::env::temp_dir().join(format!("xfce-contract-{}", std::process::id()));
        fs::create_dir(&save).unwrap();
        fs::create_dir_all(save.join("var/lib/dpkg")).unwrap();
        fs::write(save.join("var/lib/dpkg/status"), b"Package: one\n").unwrap();
        let key = base_key(&save).unwrap();
        let one = prepare_layer(&save, &key).unwrap().join("upper/persist");
        fs::write(&one, b"installed").unwrap();
        fs::write(save.join("var/lib/dpkg/status"), b"Package: two\n").unwrap();
        let key2 = base_key(&save).unwrap();
        let two = prepare_layer(&save, &key2).unwrap().join("upper/installed");
        fs::write(&two, b"new").unwrap();
        let doc = save.join(".home/work");
        fs::write(&doc, b"RESET").unwrap();
        let request = save.join(".home/.gizlet-reset-request");
        symlink(&doc, &request).unwrap();
        assert!(prepare_layer(&save, &key2).is_err());
        fs::remove_file(&request).unwrap();
        assert!(two.exists());
        fs::write(request, b"RESET\n").unwrap();
        prepare_layer(&save, &key2).unwrap();
        assert!(doc.exists() && one.exists() && !two.exists());
        assert!(prepare_layer(&save, "..").is_err());
        fs::remove_dir_all(save).unwrap();
    }

    #[test]
    fn host_resolv_conf_survives_offline_dangling_stub_symlink() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("xfce-resolv-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();

        let regular = dir.join("regular");
        fs::write(&regular, "nameserver 1.1.1.1\n").unwrap();
        assert_eq!(
            resolve_host_resolv_conf(&regular).unwrap(),
            "nameserver 1.1.1.1\n"
        );

        let stub = dir.join("stub");
        symlink("../run/systemd/resolve/stub-resolv.conf", &stub).unwrap();
        assert_eq!(resolve_host_resolv_conf(&stub).unwrap(), RESOLV_FALLBACK);

        let other_dangling = dir.join("other");
        symlink("../run/nonexistent/resolv.conf", &other_dangling).unwrap();
        assert_eq!(resolve_host_resolv_conf(&other_dangling).unwrap(), "");

        let missing = dir.join("missing");
        assert_eq!(resolve_host_resolv_conf(&missing).unwrap(), "");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn etc_bind_target_replaces_leaf_symlinks_and_rejects_directories() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("xfce-etc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let etc = dir.join("etc");
        fs::create_dir_all(&etc).unwrap();

        let regular = etc.join("machine-id");
        fs::write(&regular, "abc\n").unwrap();
        assert_eq!(
            prepare_etc_bind_target(&etc, "machine-id").unwrap(),
            regular
        );
        assert!(regular.exists());

        let link = etc.join("resolv.conf");
        symlink("../run/systemd/resolve/stub-resolv.conf", &link).unwrap();
        assert_eq!(prepare_etc_bind_target(&etc, "resolv.conf").unwrap(), link);
        assert!(fs::symlink_metadata(&link).is_err());

        let missing = etc.join("new.conf");
        assert_eq!(prepare_etc_bind_target(&etc, "new.conf").unwrap(), missing);

        let subdir = etc.join("subdir");
        fs::create_dir(&subdir).unwrap();
        assert!(prepare_etc_bind_target(&etc, "subdir").is_err());
        assert!(prepare_etc_bind_target(&etc, "../escape").is_err());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lazy_keyboard_spawns_on_show_exits_after_idle_and_recovers_on_crash() {
        let t0 = Instant::now();
        let mut kb = KeyboardState::default();
        assert_eq!(kb.on_byte(b'-', t0), KeyboardAction::None);
        assert_eq!(kb.on_byte(b'a', t0), KeyboardAction::None);

        assert_eq!(kb.on_byte(b'+', t0), KeyboardAction::Spawn(b'+'));
        assert_eq!(kb.on_byte(b'a', t0), KeyboardAction::Forward(b'a'));

        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(kb.on_byte(b'-', t1), KeyboardAction::Forward(b'-'));
        assert_eq!(
            kb.on_tick(t1 + KEYBOARD_IDLE_SHUTDOWN - Duration::from_secs(1)),
            KeyboardAction::None
        );

        // Re-showing before the idle deadline cancels shutdown without respawning.
        let t2 = t1 + Duration::from_secs(15);
        assert_eq!(kb.on_byte(b'+', t2), KeyboardAction::Forward(b'+'));
        assert_eq!(
            kb.on_tick(t2 + KEYBOARD_IDLE_SHUTDOWN + Duration::from_secs(5)),
            KeyboardAction::None
        );

        // Hide again and allow the 30s idle window to expire.
        let t3 = t2 + Duration::from_secs(2);
        assert_eq!(kb.on_byte(b'-', t3), KeyboardAction::Forward(b'-'));
        let t4 = t3 + KEYBOARD_IDLE_SHUTDOWN;
        assert_eq!(kb.on_tick(t4), KeyboardAction::CloseStdin);
        assert!(!kb.on_child_exit());

        // Unexpected exit while visible disconnects the pad socket.
        let t5 = t4 + Duration::from_secs(1);
        assert_eq!(kb.on_byte(b'+', t5), KeyboardAction::Spawn(b'+'));
        assert!(kb.on_child_exit());

        // Show arriving while a previous instance is closing respawns cleanly.
        assert_eq!(kb.on_byte(b'+', t5), KeyboardAction::Spawn(b'+'));
        assert_eq!(kb.on_byte(b'-', t5), KeyboardAction::Forward(b'-'));
        let t6 = t5 + KEYBOARD_IDLE_SHUTDOWN;
        assert_eq!(kb.on_tick(t6), KeyboardAction::CloseStdin);
        assert_eq!(kb.on_byte(b'+', t6), KeyboardAction::Respawn(b'+'));
    }
}
