#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

./scripts/dev.sh test
./scripts/dev.sh package
python=${PYTHON:-python3.12}
"$python" scripts/pack.py --verify --output "${GIZLET_DIST:-dist}"
# Confirm the built SquashFS still contains the audited Debian package database.
"$python" - <<'PY'
import hashlib
import json
from pathlib import Path
import subprocess

build = Path("bazel-bin/debian")
meta = json.loads((build / "desktop-meta.json").read_bytes())
status = subprocess.check_output(["unsquashfs", "-cat", build / "desktop.sqfs", "var/lib/dpkg/status"])
if hashlib.sha256(status).hexdigest() != meta["dpkg_status_sha256"]:
    raise SystemExit("the desktop image has a mismatched dpkg status database")
PY
# Boots the guest X11 session and checks its windows before capturing them.
./scripts/dev.sh screenshots
