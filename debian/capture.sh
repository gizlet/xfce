#!/bin/bash
# Run as gizlet under xvfb-run in an isolated, offline Debian tree.
set -euo pipefail
cd "$HOME"
mkdir -p Desktop Documents Downloads Pictures Music Videos
case $1 in
    zh_CN) export GIZLET_LANG=zh-CN ;;
    en_US) export GIZLET_LANG=en ;;
    *) exit 2 ;;
esac

# Wait only for windows in this Xvfb display. Never depend on a device, a
# running system bus or simulated metrics to draw the desktop.
window() {
    local id
    for ((i=0; i<80; i++)); do
        id=$(xdotool search --onlyvisible "$@" 2>/dev/null | tail -1 || true)
        if [[ -n $id ]]; then echo "$id"; return; fi
        sleep 0.25
    done
    echo "Missing visible window $*" >&2
    xwininfo -root -tree >&2
    return 1
}

capture() {
    xdotool mousemove 1015 750
    sleep 1
    python3 -I - "$1" <<'PY'
import gi, sys
gi.require_version('Gdk', '3.0')
from gi.repository import Gdk
root = Gdk.get_default_root_window()
assert (root.get_width(), root.get_height()) == (1024, 768)
pixels = Gdk.pixbuf_get_from_window(root, 0, 0, 1024, 768)
pixels.savev('/tmp/screenshot-' + sys.argv[1] + '.png', 'png', [], [])
PY
}

setsid /usr/local/bin/gizlet-session &
session=$!
trap 'kill -TERM -- -"$session" 2>/dev/null || true' EXIT
window --class '^xfce4-panel$' >/dev/null
window --class '^xfdesktop' >/dev/null
xprop -root _NET_SUPPORTING_WM_CHECK | grep -q 'window id # 0x'
pgrep -x -u gizlet xfwm4 >/dev/null
sleep 2
if [[ $1 == zh_CN ]]; then
    xdotool key --clearmodifiers ctrl+Escape
    capture 1
    xdotool key Escape
    xdotool key --clearmodifiers super+e
    files=$(window --class '^Thunar$')
    xdotool windowsize "$files" 595 407 windowmove "$files" 45 90
    xdotool key --clearmodifiers ctrl+alt+m
    editor=$(window --class '^Mousepad$')
    xdotool windowsize "$editor" 470 328 windowmove "$editor" 495 336
    capture 2
    # Avoid a save prompt or an overlapping application behind the dialog.
    xdotool windowminimize --sync "$editor" windowminimize --sync "$files"
    xdotool key --clearmodifiers ctrl+alt+s
    window --name '^存储与桌面$' >/dev/null
    capture 3
else
    # Exercise a second real login in English without mixing Store locales.
    xdotool key --clearmodifiers ctrl+alt+s
    window --name '^Storage & desktop$' >/dev/null
fi
