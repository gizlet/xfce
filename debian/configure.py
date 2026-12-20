"""mmdebstrap customize hook, run by the *target* Python inside the chroot."""

import hashlib
import json
import os
from pathlib import Path
import pwd
import shutil
import subprocess


def write(path, data="", mode=0o644):
    target = Path(path)
    target.unlink(missing_ok=True)
    target.write_text(data)
    target.chmod(mode)


def run(*command):
    subprocess.run(command, check=True)


def configure_accounts(epoch):
    run("groupadd", "-g", "1000", "gizlet")
    run("useradd", "-M", "-N", "-l", "-u", "1000", "-g", "1000", "-d", "/home/gizlet",
        "-s", "/bin/bash", "-p", "!", "gizlet")
    home = Path("/home/gizlet")
    home.mkdir(mode=0o700)
    os.chown(home, 1000, 1000)
    # Account tools write the wall-clock day, including for disabled accounts.
    shadow = Path("/etc/shadow")
    rows = []
    for row in shadow.read_text().splitlines():
        fields = row.split(":")
        if fields[2]:
            fields[2] = str(epoch // 86400)
        rows.append(":".join(fields) + "\n")
    shadow.write_text("".join(rows))
    for name in ("passwd-", "shadow-", "group-", "gshadow-", "subuid-", "subgid-"):
        Path("/etc", name).unlink(missing_ok=True)


def configure_apt():
    Path("/etc/apt/sources.list").unlink(missing_ok=True)
    keyring = "/usr/share/keyrings/debian-archive-keyring.gpg"
    if not Path(keyring).is_file():
        raise RuntimeError("Missing Debian keyring")
    write("/etc/apt/sources.list.d/debian.sources", f"""Types: deb
URIs: https://deb.debian.org/debian
Suites: trixie trixie-updates
Components: main
Signed-By: {keyring}

Types: deb
URIs: https://security.debian.org/debian-security
Suites: trixie-security
Components: main
Signed-By: {keyring}
""")
    apt = pwd.getpwnam("_apt")
    if not 0 < apt.pw_uid < 65536:
        raise RuntimeError("APT requires a mapped non-root sandbox user")
    for path in ("/var/lib/apt/lists/partial", "/var/cache/apt/archives/partial"):
        Path(path).mkdir(exist_ok=True, parents=True)
        os.chown(path, apt.pw_uid, 0)
        os.chmod(path, 0o700)
    return apt.pw_uid


def verify_install(lock):
    versions = subprocess.check_output([
        "dpkg-query", "-W", "-f=${Package}\t${Version}\t${Status}\\n",
    ], text=True)
    installed = {}
    for line in versions.splitlines():
        name, version, status = line.split("\t")
        if status != "install ok installed":
            raise RuntimeError(f"Incomplete package {name}: {status}")
        installed[name] = version
        if not Path("/usr/share/doc", name, "copyright").is_file():
            raise RuntimeError(f"Missing copyright file for {name}")
    expected = {p["name"]: p["version"] for p in lock["packages"]}
    if installed != expected:
        raise RuntimeError(f"Installed versions differ from lock: {installed.items() ^ expected.items()}")
    for alias in ("bin", "lib", "sbin"):
        if os.readlink("/" + alias) != "usr/" + alias:
            raise RuntimeError(f"Expected Debian usrmerge alias /{alias}")
    for program in ("apt", "dbus-run-session", "xfce4-session", "xfwm4", "xfce4-panel", "xfdesktop",
                    "thunar", "xfce4-terminal", "mousepad", "netsurf-gtk", "glxinfo", "fcitx5", "Xvfb"):
        if not shutil.which(program):
            raise RuntimeError(f"Missing executable {program}")


def main():
    # The supplied handles belong to the outer guest. Never resolve a target
    # symlink relative to the build VM's /etc, /usr or /var.
    with os.fdopen(3) as stream:
        lock = json.load(stream)
    epoch = int(os.environ["SOURCE_DATE_EPOCH"])
    verify_install(lock)
    configure_accounts(epoch)
    apt_uid = configure_apt()
    for path in ("/run", "/tmp", "/dev", "/proc", "/sys", "/media", "/mnt", "/opt/gizlet", "/usr/local/bin"):
        Path(path).mkdir(parents=True, exist_ok=True)
    os.chmod("/tmp", 0o1777)
    write("/etc/machine-id")
    write("/etc/resolv.conf")
    write("/etc/hostname", "gizlet\n")
    write("/etc/hosts", "127.0.0.1 localhost gizlet\n::1 localhost ip6-localhost\n")
    write("/usr/local/bin/gizlet-admin", mode=0o755)
    Path("/var/lib/dbus/machine-id").unlink(missing_ok=True)
    write("/etc/locale.gen", "en_US.UTF-8 UTF-8\nzh_CN.UTF-8 UTF-8\n")
    run("locale-gen")
    locales = subprocess.check_output(["locale", "-a"], text=True).splitlines()
    if not {"en_US.utf8", "zh_CN.utf8"}.issubset(locales):
        raise RuntimeError(f"Missing desktop locales: {locales}")
    run("/usr/lib/aarch64-linux-gnu/libgtk-3-0t64/gtk-query-immodules-3.0", "--update-cache")
    if "fcitx" not in Path("/usr/lib/aarch64-linux-gnu/gtk-3.0/3.0.0/immodules.cache").read_text():
        raise RuntimeError("Missing GTK 3 Fcitx input module")
    run("fc-cache", "-f")
    Path("/var/cache/ldconfig/aux-cache").unlink(missing_ok=True)
    doc = Path("/usr/share/doc/gizlet-xfce")
    doc.mkdir()
    with os.fdopen(5, "rb") as release:
        (doc / "InRelease").write_bytes(release.read())
    (doc / "packages.lock.json").write_text(json.dumps(lock, sort_keys=True, indent=1) + "\n")
    status = Path("/var/lib/dpkg/status")
    if status.stat().st_mode & 0o444 != 0o444:
        raise RuntimeError("The overlay compatibility key needs a readable dpkg status file")
    with os.fdopen(4, "w") as out:
        meta = dict(lock, apt_uid=apt_uid, gizlet_uid=1000, id_offset=1048576, source_date_epoch=epoch)
        meta["dpkg_status_sha256"] = hashlib.sha256(status.read_bytes()).hexdigest()
        json.dump(meta, out, sort_keys=True, indent=1)
        out.write("\n")


if __name__ == "__main__":
    main()
