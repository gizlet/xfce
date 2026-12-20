#!/bin/bash
# Inside krun, inspect a private writable copy of the exact shipping image.
set -euo pipefail
root=/tmp/screens
cp /in/desktop.sqfs /tmp/guest.sqfs
chmod u+w /tmp/guest.sqfs
python3 -I /in/owners.py --restore /tmp/guest.sqfs
unsquashfs -processors 2 -no-progress -quiet -d "$root" /tmp/guest.sqfs
rm /tmp/guest.sqfs
chroot "$root" test -x /usr/local/bin/gizlet-session || {
    echo 'The screenshot target requires the desktop session overlay.' >&2
    exit 1
}

# The build guest has private devices and procfs. Do not expose /in, /out or a
# host display to XFCE. Xvfb and all X clients run under the unprivileged user.
mount --rbind /dev "$root/dev"
trap 'umount -R "$root/dev"' EXIT
mount --bind /proc "$root/proc"
trap 'umount "$root/proc"; umount -R "$root/dev"' EXIT
chroot "$root" /bin/sh -ec '
    dbus-uuidgen > /etc/machine-id
    install -d -m 1777 /tmp/.X11-unix /tmp/.ICE-unix
    install -d -m 0700 -o gizlet -g gizlet /run/user/1000
    test "$(stat -c %u /home/gizlet)" = 1000
    test "$(stat -c %u /var/lib/apt/lists/partial)" = "$(id -u _apt)"
'
install -m 0644 /in/capture.sh "$root/tmp/capture.sh"
for language in zh_CN en_US; do
    chroot --userspec=1000:1000 --groups=1000 "$root" /usr/bin/env -i \
        PATH=/usr/local/bin:/usr/bin:/bin USER=gizlet LOGNAME=gizlet HOME=/home/gizlet \
        XDG_RUNTIME_DIR=/run/user/1000 SHELL=/bin/bash LANG="$language.UTF-8" \
        LIBGL_ALWAYS_SOFTWARE=1 GDK_BACKEND=x11 \
        timeout -k 5 100 xvfb-run -a -s '-screen 0 1024x768x24 -nolisten tcp' \
        /bin/bash /tmp/capture.sh "$language"
done
for n in 1 2 3; do
    # A session runs as a real user. Only export regular, genuine PNG files.
    file="$root/tmp/screenshot-$n.png"
    [[ -f "$file" && ! -L "$file" ]]
    python3 -I - "$file" <<'PY'
from pathlib import Path
import struct, sys
with Path(sys.argv[1]).open('rb') as image:
    if image.read(8) != b'\x89PNG\r\n\x1a\n' or struct.unpack('>II', image.read(16)[8:]) != (1024, 768):
        raise SystemExit('Expected a 1024x768 PNG')
PY
    install -m 0644 "$file" "/out/${!n}"
done
