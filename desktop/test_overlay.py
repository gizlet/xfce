"""Offline checks. No root access, X server, broker socket or installed desktop needed."""
import configparser
import io
import json
import os
import struct
import subprocess
import sys
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent / 'overlay'
LOCAL = ROOT / 'usr/local'
DATA = LOCAL / 'share/gizlet'
XDG = DATA / 'xdg'
CHANNELS = Path('xfce4/xfconf/xfce-perchannel-xml')
sys.path.insert(0, str(LOCAL / 'lib/gizlet'))
import session
import storage


def prop(xml, name):
    return xml.find(f".//property[@name='{name}']").attrib['value']


class TemporaryTest(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.config = self.home / '.config'
        self.runtime = self.home / 'runtime'
        self.runtime.mkdir()


class Defaults(TemporaryTest):
    def test_native_displays_and_persistence(self):
        for connector, width, height in [('XWAYLAND0', 640, 480), ('screen', 1024, 768)]:
            config = self.config / connector
            randr = f'{connector} connected primary {width}x{height}+0+0 (normal left inverted)'
            opts = session.display_options(randr)
            session.install_defaults(DATA, config, self.runtime, opts)
            files = self.runtime / 'gizlet-xdg' / CHANNELS
            for xml in files.glob('*.xml'):
                self.assertEqual(ET.parse(xml).getroot().get('name'), xml.stem)
            panel = ET.parse(files / 'xfce4-panel.xml')
            self.assertEqual(prop(panel, 'configver'), '2')
            self.assertEqual(prop(panel, 'plugin-1'), 'applicationsmenu')
            self.assertEqual(prop(panel, 'plugin-5'), 'genmon')
            self.assertTrue((ROOT / prop(panel, 'button-icon').lstrip('/')).is_file())
            self.assertLessEqual(int(prop(panel, 'size')), height // 10)
            desktop = ET.parse(files / 'xfce4-desktop.xml')
            self.assertIsNotNone(desktop.find(f".//property[@name='monitor{connector}']"))
            self.assertTrue((ROOT / prop(desktop, 'last-image').lstrip('/')).is_file())
            self.assertEqual(prop(ET.parse(files / 'xfwm4.xml'), 'use_compositing'), 'false')
            thunar = ET.parse(files / 'thunar.xml')
            self.assertLess(int(prop(thunar, 'last-window-width')), width)
            self.assertLess(int(prop(thunar, 'last-window-height')) + 80, height)
            choices = config / 'netsurf/Choices'
            self.assertIn(f"window_width:{opts['files_width']}", choices.read_text())
            choices.write_text('homepage_url:about:blank\n')
            session.install_defaults(DATA, config, self.runtime, opts)
            self.assertEqual(choices.read_text(), 'homepage_url:about:blank\n')
            self.assertFalse((config / CHANNELS).exists())
        self.assertEqual(session.display_options('screen connected 640x480+0+0')['connector'], 'screen')
        with self.assertRaises(RuntimeError):
            session.display_options('XWAYLAND0 disconnected')

    def test_user_directories_and_pinyin(self):
        text = (DATA / 'defaults/user-dirs.dirs').read_text()
        for name in ['Desktop', 'Documents', 'Downloads', 'Pictures', 'Music', 'Videos']:
            self.assertIn(f'"$HOME/{name}"', text)
        profile = configparser.ConfigParser()
        profile.read([DATA / 'defaults/fcitx5/profile', DATA / 'defaults/fcitx5/config'])
        self.assertEqual(profile['Groups/0/Items/0']['Name'], 'keyboard-us')
        self.assertEqual(profile['Groups/0/Items/1']['Name'], 'pinyin')
        self.assertEqual(profile['Hotkey/TriggerKeys']['0'], 'Control+space')

    def test_shell_and_assets(self):
        for binary in (LOCAL / 'bin').iterdir():
            self.assertTrue(os.access(binary, os.X_OK))
            subprocess.run(['sh', '-n', binary], check=True)
        for name, dimensions in [('alpenglow.png', (1024, 768)), ('apps.png', (48, 48))]:
            png = (DATA / name).read_bytes()
            self.assertEqual(png[:8], b'\x89PNG\r\n\x1a\n')
            self.assertEqual(struct.unpack('>II', png[16:24]), dimensions)
            self.assertIn(name, (DATA / 'ARTWORK').read_text())
        rc = (XDG / 'xfce4/panel/genmon-5.rc').read_text()
        self.assertIn('Command=/usr/local/bin/gizlet-ram', rc)
        self.assertIn('UpdatePeriod=1000', rc)

    def test_session_memory_footprint_and_autostart_overrides(self):
        xfce_session = ET.parse(XDG / CHANNELS / 'xfce4-session.xml')
        self.assertEqual(prop(xfce_session, 'IsFailsafe'), 'true')
        self.assertEqual(prop(xfce_session, 'Count'), '4')
        commands = [
            node.attrib['value']
            for node in xfce_session.findall(".//property[@name='Failsafe']//value")
        ]
        self.assertEqual(commands, ['xfwm4', 'xfsettingsd', 'xfce4-panel', 'xfdesktop'])
        for name in ('xfce4-notifyd.desktop', 'xdg-user-dirs.desktop'):
            entry = configparser.ConfigParser(interpolation=None)
            entry.read(XDG / 'autostart' / name, encoding='utf-8')
            self.assertEqual(entry['Desktop Entry']['Hidden'], 'true')
        launch_script = (LOCAL / 'bin/gizlet-session').read_text()
        self.assertIn('ICEAUTHORITY="$XDG_RUNTIME_DIR/ICEauthority"', launch_script)
        self.assertIn('NO_AT_BRIDGE=1', launch_script)
        self.assertIn('MALLOC_ARENA_MAX=2', launch_script)
        self.assertIn('fcitx5 -d --disable=', launch_script)
        self.assertNotIn('gizlet-keyboard', launch_script)

    def test_menu_shortcuts(self):
        keys = ET.parse(XDG / CHANNELS / 'xfce4-keyboard-shortcuts.xml')
        self.assertEqual(prop(keys, '<Primary>Escape'), 'xfce4-popup-applicationsmenu')
        self.assertEqual(prop(keys, '<Alt>Tab'), 'cycle_windows_key')
        self.assertEqual(prop(keys, '<Primary><Alt>s'), 'gizlet-desktop')
        self.assertFalse(any('FN' in key.get('name') for key in keys.iter('property')))
        menu = ET.parse(XDG / 'menus/xfce-applications.menu')
        shortcuts = {entry.text for entry in menu.findall('Layout/Filename')}
        self.assertTrue({'xfce4-web-browser.desktop', 'xfce4-file-manager.desktop',
                         'org.xfce.mousepad.desktop', 'xfce4-terminal-emulator.desktop'} <= shortcuts)
        for launcher in (LOCAL / 'share/applications').glob('*.desktop'):
            self.assertIn(launcher.name, shortcuts)
            item = configparser.ConfigParser(interpolation=None)
            item.read(launcher, encoding='utf-8')
            self.assertTrue(item['Desktop Entry']['Name[zh_CN]'])
            command = item['Desktop Entry']['Exec'].split()[0]
            self.assertTrue(os.access(ROOT / command.lstrip('/'), os.X_OK))


class Panel(TemporaryTest):
    def sample(self, metrics, pressure='', lang='en_US.UTF-8'):
        if metrics is not None:
            (self.home / 'metrics').write_text(metrics)
        (self.home / 'pressure').write_text(pressure)
        result = subprocess.run([LOCAL / 'bin/gizlet-ram', self.home], check=True, timeout=5,
                                env={'LANG': lang}, capture_output=True, encoding='utf-8')
        xml = ET.fromstring('<genmon>' + result.stdout + '</genmon>')
        self.assertEqual(xml.findtext('txtclick'), '/usr/local/bin/gizlet-desktop')
        return xml.findtext('txt/span'), xml.findtext('tool')

    def test_session_quota_and_pressure(self):
        normal = '408944640 629145600 786432000\n'
        badge, detail = self.sample(normal)
        self.assertEqual(badge.strip(), 'RAM 52%')
        self.assertIn('390 / 750 MiB', detail)
        self.assertIn('600 MiB', detail)
        self.assertIn('Save work', self.sample('80 80 100\n')[0])
        self.assertIn('请保存', self.sample(normal, 'high\n', 'zh_CN.UTF-8')[0])
        self.assertIn('App closed', self.sample(normal, 'reclaimed')[0])
        self.assertIn('Closing', self.sample(normal, 'exiting')[0])
        self.assertIn('RAM 100%', self.sample('101 90 100\n')[0])
        self.assertIn('RAM 0%', self.sample('0 9 10\n')[0])

    def test_missing_and_torn_metrics(self):
        for line in [None, '', '1 2 3', '1 2\n', '3 4 0\n', '2 10 8\n', '-1 2 3\n',
                     '0 08 100\n', '2 4 5 bad\n', '9' * 80 + ' 2 3\n', '<tag> 1 3\n']:
            self.assertEqual(self.sample(line)[0].strip(), 'RAM —')


class Storage(TemporaryTest):
    def test_hotplug_preserves_user_bookmarks(self):
        mounts = {'tf1': '9', 'tf2': '10', 'home': '12', 'shared': '14', 'exchange-tf2': '15'}
        with patch.object(session, 'CONFIG', self.config), patch.object(session, 'HOME', self.home), \
                patch.object(session, 'mounted_media', return_value=mounts), \
                patch.dict(os.environ, LANG='zh_CN.UTF-8'):
            session.refresh_volumes(self.runtime, initial=True)
            bookmarks = self.config / 'gtk-3.0/bookmarks'
            text = bookmarks.read_text()
            self.assertIn('跨档案共享', text)
            self.assertIn('文档', text)
            custom = 'file:///media/tf2/Books Library\nfile:///home/gizlet/code Work\n'
            bookmarks.write_text(text + custom)
            self.assertIn('file:///media/exchange-tf2 ', text)
            del mounts['tf2']
            del mounts['exchange-tf2']
            mounts.update({'usb-sda1': '21', 'usb-sda2': '22'})
            self.assertEqual(session.refresh_volumes(self.runtime), ['tf2'])
            self.assertEqual(session.refresh_volumes(self.runtime), [])
            text = bookmarks.read_text()
            self.assertIn(custom, text)
            self.assertNotIn('file:///media/tf2 ', text)
            self.assertEqual(text.count('file:///media/usb-sda1 '), 1)
            self.assertEqual(text.count('file:///media/usb-sda2 '), 1)
            self.assertNotIn('file:///media/exchange-tf2 ', text)
            with patch.dict(os.environ, LANG='en_US.UTF-8'):
                session.refresh_volumes(self.runtime, initial=True)
                translated = bookmarks.read_text()
                self.assertIn('/Documents Documents', translated)
                self.assertIn(custom, translated)
                self.assertNotIn('跨档案共享', translated)

    def test_reset_requires_confirmation_and_never_overwrites(self):
        marker = self.home / '.gizlet-reset-request'
        with patch.object(storage, 'RESET', marker):
            storage.queue_reset(False)
            self.assertFalse(marker.exists())
            storage.queue_reset(True)
            self.assertEqual(marker.read_bytes(), b'RESET')
            self.assertEqual(marker.stat().st_mode & 0o777, 0o600)
            with self.assertRaises(FileExistsError):
                storage.queue_reset(True)
            self.assertEqual(set(self.home.iterdir()), {self.runtime, marker})

    def test_free_space_for_ordinary_user(self):
        sample = os.statvfs_result((4096, 4096, 100, 40, 35, 0, 0, 0, 0, 255))
        with patch('os.statvfs', return_value=sample):
            self.assertEqual(storage.space('/'), (409600, 245760, 143360))

    def test_missing_or_malformed_eject_response(self):
        with patch.dict(os.environ, GIZLET_HOST_SOCK=''):
            self.assertFalse(storage.eject('tf2', '42'))
        for invalid in [b'', b'{}', b'[]\n', b'X' * storage.LIMIT + b'\n']:
            with self.assertRaises((ValueError, TypeError)):
                storage.read_message(io.BytesIO(invalid))

    def test_safe_eject_requires_current_drive_and_host_acknowledgement(self):
        class Exchange(io.BytesIO):
            def write(self, data):
                requests.append(json.loads(data))
                return len(data)

        def transact(slot='usb-sda1', mount='12', ok=True, safe=True, token='fixture'):
            requests.clear()
            replies = [{'type': 'hello'}, {'type': 'event'},
                       {'id': 1, 'ok': True, 'result': {'volumes': [
                           {'id': 'usb-sda1', 'eject_token': token}]}},
                       {'id': 2, 'ok': ok, 'result': {'safe_to_remove': safe}}]
            stream = Exchange(b''.join(json.dumps(reply).encode() + b'\n' for reply in replies))
            with patch.object(storage, 'mounted_media', return_value={'usb-sda1': '12'}):
                return storage.eject_request(stream, slot, mount)

        requests = []
        self.assertTrue(transact())
        self.assertEqual(requests, [
            {'id': 1, 'method': 'fs.external.volumes', 'params': {}},
            {'id': 2, 'method': 'fs.external.eject', 'params': {'volume': 'usb-sda1', 'token': 'fixture'}}])
        self.assertFalse(transact(safe=False))
        self.assertFalse(transact(safe='true'))
        with self.assertRaises(ValueError):
            transact(ok=False)
        for invalid in [{'mount': '11'}, {'slot': 'tf1'}, {'slot': 'home'}, {'token': None}]:
            self.assertFalse(transact(**invalid))
            self.assertLess(len(requests), 2)


if __name__ == '__main__':
    unittest.main()
