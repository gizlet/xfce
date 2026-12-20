"""Translate the uncompressed SquashFS 4.0 ID table for the Gizlet user namespace.

Bookworm's mksquashfs 4.5.1 lacks -uid-gid-offset. `-noId` leaves this one
small table uncompressed. Inodes (including symlinks) reference table slots,
so no chowns, host ID mappings, path traversal or new file tree are needed.
"""

import argparse
import os
from pathlib import Path
import struct


OFFSET = 1 << 20
COUNT = 1 << 16
IDS_PER_BLOCK = 8192 // 4


def translate(image, restore=False):
    """Validate all IDs and block boundaries before modifying any bytes."""
    with image.open("r+b") as fp:
        header = fp.read(96)
        if len(header) != 96 or header[:4] != b"hsqs" or struct.unpack_from("<HH", header, 28) != (4, 0):
            raise ValueError("Expected a little-endian SquashFS 4.0 image")
        count = struct.unpack_from("<H", header, 26)[0]
        used, start = struct.unpack_from("<QQ", header, 40)
        blocks = (count + IDS_PER_BLOCK - 1) // IDS_PER_BLOCK
        if not count or not 96 < start < start + 8 * blocks <= used <= os.fstat(fp.fileno()).st_size:
            raise ValueError("Invalid SquashFS ID table index")
        fp.seek(start)
        offsets = struct.unpack(f"<{blocks}Q", fp.read(8 * blocks))
        patches = []
        base = OFFSET if restore else 0
        end = 96
        for index, offset in enumerate(offsets):
            length = min(IDS_PER_BLOCK, count - index * IDS_PER_BLOCK)
            if offset < end or offset + 2 + length * 4 > start:
                raise ValueError("Invalid SquashFS ID block offset")
            fp.seek(offset)
            if struct.unpack("<H", fp.read(2))[0] != (0x8000 | length * 4):
                raise ValueError("Expected uncompressed owner IDs (use mksquashfs -noId)")
            ids = struct.unpack(f"<{length}I", fp.read(length * 4))
            if not all(base <= value < base + COUNT for value in ids):
                raise ValueError("UID or GID outside the 65536-ID namespace")
            delta = -OFFSET if restore else OFFSET
            patches.append((offset + 2, struct.pack(f"<{length}I", *(i + delta for i in ids))))
            end = fp.tell()
        if end != start:
            raise ValueError("Unexpected bytes between ID blocks and index")
        for pos, data in patches:
            fp.seek(pos)
            fp.write(data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--restore", action="store_true", help="restore guest IDs on a scratch copy")
    args = parser.parse_args()
    translate(args.image, args.restore)
