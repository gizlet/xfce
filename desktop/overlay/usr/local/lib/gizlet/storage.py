"""Read usage, queue a confirmed reset and ask Gizlet OS to eject drives."""
import json
import os
import socket
from pathlib import Path
from time import monotonic

from session import FOLDERS, HOME, REMOVABLE, mounted_media, tr, write_private

RESET = HOME / '.gizlet-reset-request'
RESERVE = Path('/run/gizlet/reserve')
LIMIT = 256 * 1024


def format_size(size):
    if size >= 1 << 30:
        return f'{size / (1 << 30):.1f} GiB'
    return f'{size // (1 << 20)} MiB'


def space(path):
    stats = os.statvfs(path)
    return (stats.f_blocks * stats.f_frsize,
            (stats.f_blocks - stats.f_bfree) * stats.f_frsize,
            max(0, stats.f_bavail) * stats.f_frsize)


def reserve():
    try:
        amount = RESERVE.read_text('ascii').strip()
        if amount.isdecimal():
            return int(amount)
    except (OSError, ValueError):
        pass
    return None


def shared_folders():
    with open('/proc/self/mountinfo', encoding='utf-8', errors='replace') as info:
        mounted = {line.split(' ', 5)[4] for line in info}
    return [tr(name, zh) for name, zh in FOLDERS if str(HOME / name) in mounted]


def queue_reset(confirmed):
    if confirmed:
        write_private(RESET, b'RESET', create_only=True)


def read_message(stream):
    line = stream.readline(LIMIT + 1)
    if not line.endswith(b'\n') or len(line) > LIMIT:
        raise ValueError('Missing or oversized host response')
    message = json.loads(line)
    if not isinstance(message, dict):
        raise TypeError('Host response must be an object')
    return message


def call(stream, serial, method, params):
    request = {'id': serial, 'method': method, 'params': params}
    stream.write(json.dumps(request).encode() + b'\n')
    stream.flush()
    deadline = monotonic() + 6
    while monotonic() < deadline:
        message = read_message(stream)
        if message.get('type') == 'event':
            continue
        if (message.get('id') != serial or message.get('ok') is not True or
                not isinstance(message.get('result'), dict)):
            raise ValueError('Host did not confirm request')
        return message['result']
    raise TimeoutError('Host did not respond')


def eject_request(stream, slot, mount_id):
    if not REMOVABLE.fullmatch(slot) or not mount_id:
        return False
    if read_message(stream).get('type') != 'hello':
        return False
    volumes = call(stream, 1, 'fs.external.volumes', {}).get('volumes')
    if not isinstance(volumes, list):
        return False
    for volume in volumes:
        if isinstance(volume, dict) and volume.get('id') == slot:
            token = volume.get('eject_token')
            # A replacement in the same slot must be explicitly selected again.
            if not isinstance(token, str) or not token or mounted_media().get(slot) != mount_id:
                return False
            result = call(stream, 2, 'fs.external.eject', {'volume': slot, 'token': token})
            return result.get('safe_to_remove') is True
    return False


def eject(slot, mount_id):
    address = os.environ.get('GIZLET_HOST_SOCK')
    if not address or os.geteuid() != 1000:
        return False
    try:
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(6)
            client.connect(address)
            with client.makefile('rwb') as stream:
                return eject_request(stream, slot, mount_id)
    except (OSError, TypeError, ValueError):
        return False
