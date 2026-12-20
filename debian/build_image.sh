#!/bin/sh
# Runs entirely in the ARM64 build guest. /in is immutable, /tmp is private.
set -eu
umask 022
image=/out/$1
meta=/out/$2
root=/tmp/desktop
repo=/in/repo
keyring=/usr/share/keyrings/debian-archive-keyring.gpg

# Independently verify the release and derive the lock again, including the
# exact .dsc and tarball hashes. APT then authenticates the original Packages
# index and the .debs via this same signed release in the offline copy mirror.
gpgv --keyring "$keyring" "$repo/dists/trixie/InRelease"
python3 -I /in/update_lock.py /in/packages.json --cache "$repo/dists" --offline --check
epoch=$(python3 -I -c 'import calendar, json, time
print(calendar.timegm(time.strptime(json.load(open("/in/packages.json"))["snapshot"], "%Y%m%dT%H%M%SZ")))')
export SOURCE_DATE_EPOCH="$epoch" DEBIAN_FRONTEND=noninteractive
packages=$(python3 -I -c 'import json
print(",".join(p["name"] for p in json.load(open("/in/packages.lock.json"))["packages"]))')

mmdebstrap --mode=root --variant=custom --architectures=arm64 --include="$packages" \
    --aptopt='Acquire::Languages "none"' \
    --aptopt='Acquire::By-Hash "no"' \
    --customize-hook='chroot "$1" /usr/bin/python3 -I -B - < /in/configure.py 3< /in/packages.lock.json 4> /tmp/desktop-meta.json 5< /in/repo/dists/trixie/InRelease' \
    trixie "$root" "deb [signed-by=$keyring] copy://$repo trixie main"

# mmdebstrap has now unmounted all guest resources. Device nodes are provided
# by the launcher at runtime. Keep actual package ownership everywhere else.
rm -rf "$root/dev"
mkdir -m 0755 "$root/dev"
python3 -I /in/install_overlay.py /in/overlay "$root"
if [ -d /in/overlay ]; then
    chroot "$root" test -x /usr/local/bin/gizlet-session
    chroot "$root" /usr/lib/aarch64-linux-gnu/glib-2.0/glib-compile-schemas --strict /usr/share/glib-2.0/schemas
fi
chroot "$root" dpkg --audit > /tmp/audit
if [ -s /tmp/audit ]; then cat /tmp/audit >&2; exit 1; fi

unset SOURCE_DATE_EPOCH
mksquashfs "$root" "$image" -noappend -no-progress -quiet -noId -processors 2 \
    -comp zstd -b 256K -all-time "$epoch" -mkfs-time "$epoch"
python3 -I /in/owners.py "$image"
python3 -I - "$image" "$meta" <<'PYTHON'
import hashlib, json, sys
with open("/tmp/desktop-meta.json") as stream:
    meta = json.load(stream)
with open(sys.argv[1], "rb") as image:
    meta["image_sha256"] = hashlib.file_digest(image, "sha256").hexdigest()
with open(sys.argv[2], "w") as out:
    json.dump(meta, out, sort_keys=True, indent=1)
    out.write("\n")
PYTHON
