#!/bin/bash
# Linux ARM64 only. The test mounts and any changes live inside a disposable
# tmpfs. Use a builder with the subordinate IDs in the test mapping allocated.
set -euo pipefail
self=$(realpath "$0")
if [[ ${1:-} != --fixture ]]; then
    test "$EUID" -ne 0 || { echo 'Run the integration test as a normal Linux build account.' >&2; exit 1; }
    [[ $# == 3 || $# == 5 ]] || { echo 'usage: guest-smoke.sh DESKTOP.SQFS GUEST_PROBE LESS.DEB [RUNTIME1.SQFS WESTON.SQFS]' >&2; exit 2; }
    image=$(realpath "$1"); probe=$(realpath "$2"); deb=$(realpath "$3")
    printf '%s  %s\n' dbce2dd7c649fc7a4273f173c8260fc595b05c56cc2ea859298fbb96d6749fed "$deb" | sha256sum -c -
    graphics=()
    if [[ $# == 5 ]]; then graphics=("$(realpath "$4")" "$(realpath "$5")"); fi
    before=$(sha256sum /var/lib/dpkg/status)
    unshare --map-users=0:524288:1200000 --map-groups=0:524288:1200000 --setuid=0 --setgid=0 \
        --mount --pid --fork --mount-proc --ipc --net -- /bin/bash "$self" --fixture "$image" "$probe" "$deb" "${graphics[@]}"
    test "$before" = "$(sha256sum /var/lib/dpkg/status)"
    echo 'Host package database unchanged.'
    exit 0
fi
# This helper requires our fresh PID and unprivileged user namespace.
[[ $EUID = 0 && $$ = 1 ]] && grep -Eq '^\s*0\s+524288\s+1200000\s*$' /proc/self/uid_map || exit 2
mount --make-rprivate /
mount -t tmpfs -o mode=0755,size=3500M,nosuid,nodev tmpfs /mnt
cd /mnt
mkdir fixture
cd fixture
cp "$3" probe
chmod 755 probe
mkdir -p save/.home rt west ipc run shared
unsquashfs -processors 2 -no-xattrs -no-progress -quiet -d lower "$2"
test "$(stat -c %u lower)" = 1048576
cp "$4" shared/less.deb
chmod 644 shared/less.deb
mount --bind lower lower
mount -o remount,bind,ro,nodev,nosuid lower
touch wayland
printf '100 200 300\n' > ipc/metrics
printf 'normal\n' > ipc/pressure
chown -R 20233:20233 save ipc run shared wayland
chmod 0700 save save/.home ipc run shared
mkdir -p dev/dri
for d in null zero random urandom tty full; do touch "dev/$d"; mount --bind "/dev/$d" "dev/$d"; done
mount --rbind dev /dev
# Match the Launcher on both fresh and previously initialized profiles.
# Keep the fixture's separate host-side setup under its own umask.
probe_as_app() (
    umask 077
    exec timeout -k 3 60 ./probe "$@"
)
for mode in install remove; do
    echo "== $mode =="
    if [[ $mode = remove ]]; then
        chmod 0770 save/overlay/*/upper
    fi
    probe_as_app
    test "$(stat -c %a save/overlay/*/upper)" = 755
    test "$(stat -c %a save)" = 700
    test "$(stat -c %a save/.home)" = 700
    test ! -e lower/usr/bin/less
    test -f save/.home/from-login
    test "$(stat -c %u save/.home/from-login)" = 20233
    test ! -e run/root/usr
done

# Host-like ownership for TF1 is 0:1000 with dmask 0007. This private tmpfs
# exercises the group permissions separately from the OS test on real exFAT.
mount -t tmpfs -o mode=0755,nosuid,nodev,noexec,size=12m tmpfs /media
exchange=/media/tf1/shared/io.gizlet.xfce
mkdir -p "$exchange"/{Desktop,Documents,Downloads,Pictures,Music,Videos}
chown -R 0:1000 "$exchange"
chmod 0770 "$exchange" "$exchange"/*
probe_as_app --sharing
probe_as_app --after-reset
test ! -e save/.home/Documents/sample
test "$(cat "$exchange/Documents/sample")" = exchange
test ! -e "$exchange/from-login"
# A small, disposable save partition must reject startup without filling it.
mount -t tmpfs -o mode=0700,uid=20233,gid=20233,nosuid,nodev,size=128m tmpfs save
if timeout -k 3 30 ./probe >low-storage.log 2>&1; then exit 1; fi
grep -F 'Insufficient storage left' low-storage.log
umount save

if [[ $# == 6 ]]; then
    # Exercise the exact rootful Xwayland client and XFCE entry with packaged
    # libraries. This headless run has neither a DRM display nor a physical FN.
    unsquashfs -processors 2 -no-xattrs -no-progress -quiet -force -d rt "$5"
    unsquashfs -processors 2 -no-xattrs -no-progress -quiet -force -d west "$6"
    mount -t tmpfs -o mode=1777,nosuid,nodev,size=16m tmpfs /tmp
    export GIZLET_RUNTIME_1="$PWD/rt" XDG_RUNTIME_DIR="$PWD/run" HOME="$PWD/save/.home"
    export CRUSTY_SHOW_CURSOR=1 WESTON_DISABLE_XWAYLAND=1 WESTON_HEADLESS_WIDTH=640 WESTON_HEADLESS_HEIGHT=480
    wrapper=(setpriv --reuid=20233 --regid=20233 --clear-groups --no-new-privs -- /bin/sh "$PWD/west/westonwrap.sh")
    "${wrapper[@]}" headless pixman kiosk system
    trap '"${wrapper[@]}" cleanup' EXIT
    rm wayland
    mv "run/$(cat run/westonwrap/session-*/socket.name)" wayland
    chmod 0700 save/overlay/*/upper
    (umask 077 && exec ./probe --graphical) &
    session=$!
    # The deadline applies only to this PID namespace. Check readiness, not
    # just process creation, and require all essential XFCE processes to live.
    # shellcheck disable=SC2016  # $1 belongs to the new sh process.
    timeout 45 sh -ec 'until pgrep -x xfwm4 && pgrep -x xfce4-panel && pgrep -x xfdesktop; do kill -0 "$1"; sleep 0.25; done' check "$session"
    kill -TERM "$session"
    wait "$session"
    echo 'Full-screen Xwayland and Xfce started under the mapped login.'
fi
