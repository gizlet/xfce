# Gizlet Desktop notices

The desktop launcher, packaging and original Store graphics are distributed under the MIT license in this package. The wallpaper has its own dedication in the source tree. Xfce, Debian and all bundled software retain their individual licenses. This is a project of Gizlet contributors, independent of the Debian and Xfce projects.

Each installed Debian package includes its copyright and distribution terms in `/usr/share/doc/<package>/copyright`. Common texts are under `/usr/share/common-licenses/`. The signed archive release, the exact binary and source versions and their checksums are under `/usr/share/doc/gizlet-xfce/`. The accompanying `desktop-meta.json` identifies this image.

Use [the release matching the installed version](https://github.com/gizlet/xfce/releases) to download `io.gizlet.xfce-<version>-source.tar`, `io.gizlet.xfce-<version>-NOTICE.md` and `SHA256SUMS`. The source archive contains the corresponding Debian source packages, including upstream sources, Debian patches and build instructions. The same tag contains the Rust sources, pinned dependencies and the complete build scripts for this release. The shared Weston and Gizlet OS runtimes are distributed separately.

The Rust entry includes [Gizlet device-input](https://github.com/gizlet/device-input) and libraries recorded in `Cargo.lock`. See `THIRD_PARTY.txt` for included Rust license notices.
