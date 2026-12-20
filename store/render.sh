#!/bin/sh
# Render the two independent, font-free vector compositions from this directory.
set -eu
cd "$(dirname "$0")"
export MAGICK_THREAD_LIMIT=2

rsvg-convert -w 2048 icon.svg |
    magick png:- -strip -resize 512x512 -depth 8 PNG24:icon.png
rsvg-convert -w 3840 cover.svg |
    magick png:- -strip -resize 1920x1080 -depth 8 -sampling-factor 4:4:4 -quality 94 cover.jpg
