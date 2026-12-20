//! The host owns these limits. A package must not emulate this contract on an
//! older system or accept a scope that only protects some of its descendants.
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const APP: &str = "io.gizlet.xfce";
pub const GROUP: &str = "/system.slice/gizlet-app-io.gizlet.xfce.scope";
pub const MIB: u64 = 1024 * 1024;
pub const HEADROOM: u64 = 256 * MIB;
pub const BASE: u32 = 1048576;
pub const LOGIN: u32 = 1000;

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
}
