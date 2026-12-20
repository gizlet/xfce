#!/bin/sh
# Assemble only the final, namespace-mapped image after applying the UI files.
set -eu
umask 022
image=/out/$1
meta=/out/$2
root=/tmp/desktop
epoch=$(python3 -I -c 'import json; print(json.load(open("/in/desktop-base.json"))["source_date_epoch"])')
unsquashfs -processors 2 -no-progress -quiet -d "$root" /in/desktop-base.sqfs
# Only the offline mirror needs Acquire::By-Hash disabled. Preserve Debian's
# normal update behavior, translations and signed-by policy on the device.
chroot "$root" rm -f /etc/apt/apt.conf.d/99mmdebstrap /var/log/fontconfig.log
# mksquashfs normalized font directory mtimes in the base. Regenerate the
# cache against these timestamps so the first launch can reuse the CJK scans.
chroot "$root" fc-cache -f
python3 -I /in/install_overlay.py /in/overlay "$root"
if [ -d /in/overlay ]; then
    chroot "$root" test -x /usr/local/bin/gizlet-session
    chroot "$root" /usr/lib/aarch64-linux-gnu/glib-2.0/glib-compile-schemas --strict /usr/share/glib-2.0/schemas
fi

mksquashfs "$root" "$image" -noappend -no-progress -quiet -noId -processors 2 \
    -comp zstd -Xcompression-level 9 -b 256K -all-time "$epoch" -mkfs-time "$epoch"
python3 -I /in/owners.py "$image"
python3 -I - "$image" "$meta" <<'PYTHON'
import hashlib, json, sys
with open("/in/desktop-base.json") as stream:
    meta = json.load(stream)
with open(sys.argv[1], "rb") as image:
    meta["image_sha256"] = hashlib.file_digest(image, "sha256").hexdigest()
with open(sys.argv[2], "w") as out:
    json.dump(meta, out, sort_keys=True, indent=1)
    out.write("\n")
PYTHON
