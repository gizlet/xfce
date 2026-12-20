#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

python=${PYTHON:-python3.12}
bazel=${BAZEL:-bazel}
dist=${GIZLET_DIST:-dist}
# The Store target describes the handheld. Its entry is a self-contained musl ELF.
handheld=aarch64-unknown-linux-gnu
rust_target=aarch64-unknown-linux-musl

build() {
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld} \
        cargo build --locked --release --target "$rust_target" --bin launch
    "$bazel" build //:desktop
}

case ${1:-} in
    build) build ;;
    test)
        cargo test --locked
        "$python" -B src/pad/test_keyboard.py
        "$python" -B desktop/test_overlay.py
        "$python" -I scripts/test_image.py
        "$python" -m unittest discover -s tests -p 'test_packaging.py'
        ;;
    package)
        if [ "$#" -gt 2 ] || [ "${2-$handheld}" != "$handheld" ]; then
            echo "The desktop only supports $handheld." >&2
            exit 2
        fi
        build
        "$python" scripts/pack.py --launcher "${CARGO_TARGET_DIR:-target}/$rust_target/release/launch" --output "$dist"
        ;;
    screenshots)
        "$bazel" build //:screenshots
        mkdir -p store
        install -m 644 bazel-bin/debian/screenshot-1.png store/desktop.png
        install -m 644 bazel-bin/debian/screenshot-2.png store/files.png
        install -m 644 bazel-bin/debian/screenshot-3.png store/workspace.png
        ;;
    sources)
        "$bazel" build //:desktop
        "$python" scripts/sources.py --output "$dist/sources"
        ;;
    run)
        # Only the host can prepare the mount, user mapping and memory guard.
        if ! command -v gizlet >/dev/null 2>&1; then
            echo 'Run on Gizlet OS after installing the package, or use ./scripts/dev.sh screenshots for the X11 preview.' >&2
            exit 2
        fi
        shift
        exec gizlet run io.gizlet.xfce "$@"
        ;;
    *) echo "Usage: $0 build|test|package [TARGET]|screenshots|sources|run [ARGS...]" >&2; exit 2 ;;
esac
