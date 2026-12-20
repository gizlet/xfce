"""Install regular files into the image without following links in either tree."""

import os
from pathlib import Path
import shutil
import stat
import sys


def install(source, root):
    if source.is_symlink() or root.is_symlink():
        raise ValueError("Expected real overlay and root directories")
    if not source.exists():
        return
    for directory, dirs, files in os.walk(source, followlinks=False):
        directory = Path(directory)
        target = root / directory.relative_to(source)
        # The parent has been checked on the previous iteration. Reject all
        # links including Debian's /bin, /lib and /sbin usrmerge aliases.
        for name in dirs:
            if (directory / name).is_symlink() or (target / name).is_symlink():
                raise ValueError(f"Symlink in overlay path: {target / name}")
            (target / name).mkdir(exist_ok=True)
        for name in files:
            src = directory / name
            dst = target / name
            mode = src.lstat().st_mode
            if not stat.S_ISREG(mode) or dst.is_symlink():
                raise ValueError(f"Non-regular overlay path: {dst}")
            # A replacement gets a new inode even if the old file was hardlinked.
            dst.unlink(missing_ok=True)
            with src.open("rb") as reader, dst.open("xb") as writer:
                shutil.copyfileobj(reader, writer)
                os.fchmod(writer.fileno(), mode & 0o777)


if __name__ == "__main__":
    install(Path(sys.argv[1]), Path(sys.argv[2]))
