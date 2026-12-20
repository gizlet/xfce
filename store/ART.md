# Gizlet Desktop · 质子桌面

The golden folder opens onto a mountain lake at sunset. On the cover the lake spills over the paper edge into the water below. The icon keeps the pointer, sun and snowy peak legible in the handheld Launcher. The Store supplies the localized title. Use deep pine `#104A42`, the icon’s dominant color, for the plain cartridge shell.

| Editable source | Store export | Review sizes |
| --- | --- | --- |
| [icon.svg](icon.svg) | [icon.png](icon.png), opaque sRGB | 512×512, 128×128, 64×64 |
| [cover.svg](cover.svg) | [cover.jpg](cover.jpg), sRGB | 1920×1080, 640×360 |

## Rebuild

From the repository root, run `sh store/render.sh`. The script renders both SVGs above their final resolution, downsamples them and strips metadata. It uses `rsvg-convert` from librsvg and `magick` from ImageMagick 7. The committed exports used librsvg 2.63.4, Cairo 1.18.6 and ImageMagick 7.1.2-36. Other versions and JPEG encoders can produce different bytes.

## Provenance and license

The Gizlet Desktop contributors created both illustrations for this project. The SVG paths, gradients and repeated shapes define the entire scene, including the folder and pointer. Both compositions are independent and use no external artwork, fonts, logos or screenshots.

The SVGs, their PNG and JPEG exports, and [render.sh](render.sh) are distributed under the project’s [MIT license](https://spdx.org/licenses/MIT.html).
