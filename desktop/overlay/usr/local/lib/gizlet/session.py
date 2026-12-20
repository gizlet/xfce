"""Xfce system defaults, private preferences and OS-managed media shortcuts."""
import os
import re
import subprocess
from pathlib import Path
from string import Template
from tempfile import NamedTemporaryFile

DATA = Path('/usr/local/share/gizlet')
HOME = Path.home()
CONFIG = HOME / '.config'
USB = r'usb-sd[a-z]+[0-9]*'
REMOVABLE = re.compile(fr'tf2|{USB}')
MEDIA = re.compile(fr'exchange-tf2|tf2|{USB}|tf1|home|shared')
FOLDERS = [('Desktop', '桌面'), ('Documents', '文档'), ('Downloads', '下载'),
           ('Pictures', '图片'), ('Music', '音乐'), ('Videos', '视频')]


def tr(english, chinese):
    return chinese if os.environ.get('LANG', '').startswith('zh') else english


def display_options(randr):
    # Xfdesktop 4.20 looks up the physical XRandR connector name. Xwayland
    # usually reports XWAYLAND0, while the offline Xvfb guest uses screen.
    active = re.search(r'^([A-Za-z0-9_.-]+) connected (?:primary )?(\d+)x(\d+)\+',
                       randr, flags=re.MULTILINE)
    if not active:
        raise RuntimeError('No active X11 monitor')
    connector, width, height = active.groups()
    compact = int(width) < 900 or int(height) < 650
    return {
        'connector': connector,
        'font': 10 if compact else 12,
        'mono': 9 if compact else 11,
        'panel': 35 if compact else 44,
        'icon': 20 if compact else 24,
        'desktop_icon': 34 if compact else 46,
        'files_width': 566 if compact else 746,
        'files_height': 353 if compact else 487,
        'sidebar': 153 if compact else 204,
        'terminal': '72x20' if compact else '80x25',
    }


def write_private(path, contents, *, create_only=False):
    """Finish the file before readers see it. Never replace a user's defaults."""
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=path.parent, delete=False) as temp:
        try:
            temp.write(contents)
            temp.close()
            if create_only:
                os.link(temp.name, path)
            else:
                os.replace(temp.name, path)
        finally:
            Path(temp.name).unlink(missing_ok=True)


def install_defaults(data, config, runtime, options):
    # Xfconf reads system files in reverse XDG_CONFIG_DIRS order, then the
    # personal channel. Only regenerate the transient system defaults.
    channels = runtime / 'gizlet-xdg/xfce4/xfconf/xfce-perchannel-xml'
    channels.mkdir(parents=True, exist_ok=True)
    for source in (data / 'channels').glob('*.xml'):
        rendered = Template(source.read_text(encoding='utf-8')).substitute(options)
        (channels / source.name).write_text(rendered, encoding='utf-8')
    defaults = data / 'defaults'
    for source in defaults.rglob('*'):
        if source.is_file():
            target = config / source.relative_to(defaults)
            if not target.exists():
                try:
                    contents = source.read_bytes()
                    if source.name == 'Choices':
                        contents = Template(contents.decode()).substitute(options).encode()
                    write_private(target, contents, create_only=True)
                except FileExistsError:
                    pass


def mounted_media():
    # Ignore temporary mountpoint directories before bind or after detach.
    mounts = {}
    with open('/proc/self/mountinfo', encoding='utf-8', errors='replace') as info:
        for line in info:
            fields = line.split(' ', 5)
            point = fields[4]
            if point.startswith('/media/') and MEDIA.fullmatch(point[7:]) and os.path.isdir(point):
                mounts[point[7:]] = fields[0]
    return mounts


def volume_name(slot):
    if slot.startswith('exchange-'):
        return tr('Exchange · ', '交换 · ') + volume_name(slot[9:])
    return {
        'home': tr('Public home', '公共主目录'),
        'shared': tr('Shared files', '跨档案共享'),
        'tf1': 'TF1', 'tf2': 'TF2',
    }.get(slot, slot.replace('usb-', 'USB · '))


def bookmark_text(previous, home, mounts):
    # Thunar already lists Home and Desktop. Keep user additions and edits,
    # managing only exact mount URIs, never folders inside a volume.
    defaults = {(home / en).as_uri(): (en, zh) for en, zh in FOLDERS if en != 'Desktop'}
    if previous is None:
        personal = [f'{uri} {tr(*names)}' for uri, names in defaults.items()]
    else:
        personal = []
        for line in previous.splitlines():
            uri, _, label = line.partition(' ')
            if uri.startswith('file:///media/') and MEDIA.fullmatch(uri.removeprefix('file:///media/')):
                continue
            if uri in defaults and label in defaults[uri]:
                line = f'{uri} {tr(*defaults[uri])}'
            personal.append(line)
    media = [f'file:///media/{name} {volume_name(name)}' for name in sorted(mounts)]
    return ''.join(line + '\n' for line in personal + media)


def refresh_volumes(runtime, *, initial=False):
    mounts = mounted_media()
    bookmarks = CONFIG / 'gtk-3.0/bookmarks'
    previous = bookmarks.read_text('utf-8', errors='surrogateescape') if bookmarks.exists() else None
    updated = bookmark_text(previous, HOME, mounts)
    if previous != updated:
        write_private(bookmarks, updated.encode('utf-8', errors='surrogateescape'))
    state = runtime / 'gizlet-volumes'
    old = state.read_text('utf-8') if state.is_file() and not initial else ''
    fingerprint = ''.join(f'{mid}:/media/{slot},' for slot, mid in mounts.items())
    write_private(state, (fingerprint + '\n').encode())
    return [slot for slot in re.findall(r'\d+:/media/([^,]+),', old)
            if REMOVABLE.fullmatch(slot) and slot not in mounts]


def prepare(runtime):
    randr = subprocess.check_output(['xrandr', '--current'], text=True, timeout=5)
    install_defaults(DATA, CONFIG, runtime, display_options(randr))
    refresh_volumes(runtime, initial=True)
