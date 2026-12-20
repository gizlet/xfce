#!/bin/sh
# Assemble only the final, namespace-mapped image after applying the UI files.
set -eu
umask 022
image=/out/$1
meta=/out/$2
root=/tmp/desktop
epoch=$(python3 -I -c 'import json; print(json.load(open("/in/desktop-base.json"))["source_date_epoch"])')
unsquashfs -processors 2 -no-progress -quiet -d "$root" /in/desktop-base.sqfs
python3 -I /in/install_overlay.py /in/overlay "$root"
if [ -d /in/overlay ]; then
    chroot "$root" test -x /usr/local/bin/gizlet-session
    chroot "$root" /usr/lib/aarch64-linux-gnu/glib-2.0/glib-compile-schemas --strict /usr/share/glib-2.0/schemas
fi

mksquashfs "$root" "$image" -noappend -no-progress -quiet -noId -processors 2 \
    -comp zstd -b 256K -all-time "$epoch" -mkfs-time "$epoch"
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
