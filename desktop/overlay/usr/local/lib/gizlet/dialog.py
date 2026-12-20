"""Compact GTK 3 controls, loaded only while a dialog is open."""
import os
import subprocess
from threading import Thread

import gi

gi.require_version('Gtk', '3.0')
from gi.repository import GLib, Gtk

from session import REMOVABLE, mounted_media, tr, volume_name
import storage


def label(text, style=None):
    widget = Gtk.Label(label=text, xalign=0, wrap=True, max_width_chars=45)
    if style:
        widget.get_style_context().add_class(style)
    return widget


def column(spacing=9):
    return Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing)


def row(left, right):
    box = Gtk.Box(spacing=8)
    box.pack_start(left, True, True, 0)
    box.pack_end(right, False, False, 0)
    return box


def message(parent, heading, detail, action=None):
    dialog = Gtk.MessageDialog(transient_for=parent, modal=True, text=heading,
                               message_type=Gtk.MessageType.WARNING if action else Gtk.MessageType.INFO)
    dialog.format_secondary_text(detail)
    if action:
        dialog.add_button(tr('Cancel', '取消'), Gtk.ResponseType.CANCEL)
        button = dialog.add_button(action, Gtk.ResponseType.ACCEPT)
        button.get_style_context().add_class('destructive-action')
        dialog.set_default_response(Gtk.ResponseType.CANCEL)
    else:
        dialog.add_button(tr('Close', '关闭'), Gtk.ResponseType.CLOSE)
    result = dialog.run()
    dialog.destroy()
    return result == Gtk.ResponseType.ACCEPT


def ask_reset(parent, button):
    confirmed = message(
        parent, tr('Reset Debian on next start?', '下次启动时重置 Debian？'),
        tr('This removes installed software and system changes for this profile. '
           'Your home folder, personal settings and shared files will stay.',
           '将删除本档案安装的软件和系统改动。保留个人主目录、个人设置及共享文件。'),
        tr('Reset on next start', '下次启动时重置'))
    if not confirmed:
        return
    try:
        storage.queue_reset(confirmed)
    except OSError:
        message(parent, tr('Could not schedule reset', '未能安排重置'),
                tr('Check free space and your home folder permissions.', '请检查可用空间及主目录权限。'))
        return
    button.set_sensitive(False)
    button.set_label(tr('Reset scheduled', '已安排重置'))
    message(parent, tr('Reset scheduled', '已安排重置'),
            tr('Save your work and log out. Debian will reset the next time you start the desktop.',
               '请保存工作并注销。下次进入桌面时将重置 Debian。'))


def overview(parent):
    page = column()
    total, used, free = storage.space('/')
    reserve = storage.reserve()
    low = reserve is not None and free <= reserve
    size = storage.format_size
    page.add(row(label(tr('System storage', '系统存储'), 'heading'),
                 label(f'{size(used)} / {size(total)}')))
    bar = Gtk.ProgressBar(fraction=used / total if total else 0)
    if low:
        bar.get_style_context().add_class('warning')
    page.add(bar)
    status = tr(f'{size(free)} available', f'可用 {size(free)}')
    if reserve is not None:
        status += tr(f' · Keep {size(reserve)} free for saves and updates.',
                     f' · 请为存档与更新预留 {size(reserve)}。')
    if low:
        status += tr(' Free space before installing software.', ' 安装软件前请先清理空间。')
    page.add(label(status, 'warning' if low else None))
    page.add(Gtk.Separator())
    shared = storage.shared_folders()
    if shared:
        page.add(label(tr('Shared across profiles', '以下文件夹跨档案共享'), 'heading'))
        page.add(label(tr(', '.join(shared) + '. Keep private files elsewhere in Home.',
                          '、'.join(shared) + '。请将私密文件保存在主目录的其他位置。')))
    else:
        page.add(label(tr('Your home folders are private to this profile.', '本档案的主目录文件夹未共享。')))
    button = Gtk.Button(label=tr('Reset Debian…', '重置 Debian…'))
    if storage.RESET.exists():
        button.set_label(tr('Reset scheduled', '已安排重置'))
        button.set_sensitive(False)
    button.connect('clicked', lambda sender: ask_reset(parent, sender))
    page.add(row(label(tr('Software and system changes', '软件和系统改动'), 'heading'), button))
    return page


class Drives:
    def __init__(self, dialog):
        self.dialog = dialog
        self.page = column()
        self.current = None
        self.ejecting = False
        self.update()

    def update(self):
        volumes = mounted_media()
        if self.ejecting or self.current == volumes:
            return True
        self.current = volumes
        for child in self.page.get_children():
            child.destroy()
        if not volumes:
            self.page.add(label(tr('No drives available. Gizlet OS manages drive access.',
                                   '暂无可用设备。请在质子 OS 中管理访问权限。')))
        else:
            self.page.add(label(tr('Close files before ejecting. Wait for the safe removal message.',
                                   '请先关闭文件。点击弹出后，请等待可安全拔出的提示。')))
        for slot in sorted(volumes):
            path = '/media/' + slot
            line = Gtk.Box(spacing=8)
            open_button = Gtk.Button(label=volume_name(slot))
            open_button.connect('clicked', lambda _, path=path: subprocess.Popen(['thunar', path]))
            line.pack_start(open_button, False, False, 0)
            try:
                free = storage.format_size(storage.space(path)[2])
                line.pack_start(label(tr(f'{free} free', f'可用 {free}')), True, True, 0)
            except OSError:
                open_button.set_sensitive(False)
            if REMOVABLE.fullmatch(slot):
                button = Gtk.Button(label=tr('Eject', '弹出'))
                button.connect('clicked', self.eject, slot, volumes[slot])
                line.pack_end(button, False, False, 0)
            self.page.add(line)
        self.page.show_all()
        return True

    def eject(self, button, slot, mount_id):
        if slot.startswith('usb-') and not message(
                self.dialog, volume_name(slot),
                tr('Eject this entire USB drive? All its partitions will disconnect.',
                   '弹出整个 USB 设备？此设备上的所有分区都将断开。'),
                tr('Eject drive', '弹出设备')):
            return
        self.ejecting = True
        self.page.set_sensitive(False)
        button.set_label(tr('Ejecting…', '正在弹出…'))

        def worker():
            safe = storage.eject(slot, mount_id)
            GLib.idle_add(self.complete, slot, safe)

        Thread(target=worker, daemon=True).start()

    def complete(self, slot, safe):
        if not self.dialog.get_visible():
            return False
        if safe:
            text = tr('It is safe to remove this drive.', '现在可以安全拔出此设备。')
        else:
            text = tr('Do not unplug this drive. Close open files, then check access in Gizlet OS.',
                      '请勿拔出设备。请关闭打开的文件，并在质子 OS 中检查权限。')
        message(self.dialog, volume_name(slot), text)
        self.ejecting = False
        self.page.set_sensitive(True)
        self.current = None
        self.update()
        return False


def guide():
    page = column(6)
    for title, help_text in [
        (tr('Controller', '手柄'),
         tr('Left stick moves the pointer. Use the D-pad for fine moves and the right stick to scroll. '
            'A clicks or drags. B opens the context menu.',
            '左摇杆移动指针，方向键微调，右摇杆滚动。A 点击或按住拖拽，B 打开右键菜单。')),
        (tr('Applications and input', '应用和输入'),
         tr('Start opens applications. Use the shoulders to switch windows and X for the keyboard. '
            'Ctrl+Space toggles Pinyin. FN opens the system menu.',
            'Start 打开应用菜单，肩键切换窗口，X 显示键盘。Ctrl+空格切换拼音，FN 打开系统菜单。')),
        (tr('Software in this profile', '本档案的软件'),
         tr('In Terminal, use gizlet-admin with apt, apt-get or dpkg. For example,',
            '在终端中使用 gizlet-admin 运行 apt、apt-get 或 dpkg。例如')),
    ]:
        page.add(label(title, 'heading'))
        page.add(label(help_text))
    example = label('gizlet-admin apt update\ngizlet-admin apt install less')
    example.set_selectable(True)
    page.add(example)
    return page


def settings():
    window = Gtk.Dialog(title=tr('Storage & desktop', '存储与桌面'))
    window.set_name('gizlet-settings')
    window.set_default_size(520, 363)
    window.set_position(Gtk.WindowPosition.CENTER)
    window.add_button(tr('Close', '关闭'), Gtk.ResponseType.CLOSE)
    header = row(label(tr('Gizlet Desktop', '质子桌面')), label('Debian  ·  Xfce', 'badge'))
    header.set_name('gid-header')
    content = window.get_content_area()
    content.pack_start(header, False, False, 0)
    book = Gtk.Notebook()
    drives = Drives(window)
    for text, page in [(tr('Storage', '存储空间'), overview(window)),
                       (tr('Drives', '存储设备'), drives.page),
                       (tr('Guide', '使用指南'), guide())]:
        page.set_border_width(13)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.add(page)
        book.append_page(scroll, Gtk.Label(label=text))
    content.pack_start(book, True, True, 0)
    window.show_all()
    timer = GLib.timeout_add_seconds(2, drives.update)
    window.run()
    GLib.source_remove(timer)
    window.destroy()


def display(action):
    if action == 'logout':
        if message(None, tr('Log out of Gizlet Desktop?', '注销质子桌面？'),
                   tr('Save your work before returning to the launcher.', '返回启动器前请保存工作。'),
                   tr('Log out', '注销')):
            os.execlp('xfce4-session-logout', 'xfce4-session-logout', '--logout')
    else:
        settings()
