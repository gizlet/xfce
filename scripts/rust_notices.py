#!/usr/bin/env python3
"""Collect the actual MIT license texts of the locked ARM64 Rust graph."""
import json
from pathlib import Path
import subprocess


def generate():
    meta = subprocess.check_output(['cargo', 'metadata', '--locked', '--format-version=1',
                                    '--filter-platform', 'aarch64-unknown-linux-musl'])
    notices = {}
    for package in json.loads(meta)['packages']:
        if package['name'] == 'gizlet-xfce':
            continue
        if 'MIT' not in package['license']:
            raise ValueError('Check license of ' + package['name'])
        root = Path(package['manifest_path']).parent
        src = next(root / name for name in ('LICENSE-MIT', 'LICENSE') if (root / name).is_file())
        content = '\n'.join(s.rstrip() for s in src.read_text().strip().splitlines())
        notices.setdefault(content, []).append(f"{package['name']} {package['version']}")
    return '\n\n'.join(', '.join(sorted(nodes)) + '\n\n' + body
                         for body, nodes in sorted(notices.items(), key=lambda item: sorted(item[1]))) + '\n'


if __name__ == '__main__':
    Path('THIRD_PARTY.txt').write_text(generate())
