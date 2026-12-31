# Gizlet Desktop · 质子桌面

Run Xfce and a private Debian 13 environment as a foreground application on an ARM64 Gizlet OS handheld. Open the applications menu with Start. Use the sticks to point and scroll, or connect a keyboard and mouse in the host Bluetooth settings. FN always belongs to Gizlet OS.

**Development channel.** Requires the Gizlet OS desktop memory guard and user namespace allocator, plus Runtime 1 and the Store dependency [Westonpack](https://github.com/gizlet/runtime-westonpack). An older Launcher cannot provide these protections and the entry refuses to run. Hardware qualification includes the physical FN recovery test on a 1 GB machine. This Linux desktop cannot run in a browser. It uses Linux user, mount and PID namespaces, OverlayFS, the input broker and a local DRM seat.

## Using the desktop

| Control | Desktop | On-screen keyboard |
| --- | --- | --- |
| Left stick / D-pad | Move / nudge pointer | Select key |
| Right stick | Scroll in both directions | |
| A | Click or hold and drag | Type selection |
| B | Context menu | Backspace |
| X | Open keyboard | Close keyboard |
| Y | Escape | Space |
| Start | Applications | Enter |
| L1 / R1 | Previous / next window | Move caret |
| L2 / R2 | | Shift / symbols |
| Select / R3 | | Switch input method / move keyboard |

The controller follows Gizlet device-input and the profile's A/B setting. A physical keyboard and mouse work alongside it. Ctrl+Space selects Pinyin, Super+E opens Thunar, Ctrl+Alt+T opens a terminal and Ctrl+Alt+S opens storage. Save your work before quitting. Use the desktop logout action or FN → Quit. The OS may end high-memory programs or the entire session under pressure. Unsaved edits can be lost.

Use `gizlet-admin apt update`, then `gizlet-admin apt install less` in a terminal. APT's `_apt` account cannot read local `.deb` files directly from the group-restricted TF1 exchange folder. Use the Debian repositories for package installation. `gizlet-admin apt remove less` removes it. Use `gizlet-admin dpkg --configure -a` to finish an interrupted configuration. `gizlet-admin shell` opens a shell as root **inside this Debian instance**. Only install software you trust. The instance shares the host kernel and has access to the files you share with the desktop. System services, host driver installation and arbitrary device access are outside this app's scope.

## Persistent files

- A read-only `desktop.sqfs` and a writable layer under `$GIZLET_SAVE_DIR/overlay/<base-key>/` form the system tree. The key includes the Debian package database. A different base selects an independent layer, preserving the previous one for rollback. The Xfce configuration and private documents stay in `$GIZLET_SAVE_DIR/.home` across updates and resets.
- The Launcher keeps the save directory and `.home` private (`0700`). At startup the desktop makes the top of its writable OverlayFS layer traversable (`0755`) because it becomes Debian's `/`. This also repairs previously created layers under restrictive host umasks without resetting packages, changing file modes inside the layer or changing the host's umask.
- On four-partition cards, empty standard folders in your home are mapped to `GIZLETDATA/shared/io.gizlet.xfce/{Desktop,Documents,Downloads,Pictures,Music,Videos}`. Other profiles and anyone using the card can see these files. Existing nonempty private folders stay private. On older cards use `/media/shared` inside the guest. The ext4 data partition must retain room for saves and updates. Check free space before installing packages.
- The host controls removable volumes. Use the per-profile `fs.external` permission in app details for supported operations such as safe eject. Availability depends on board, OS image and USB mode. On R36MAX2 the onboard wireless chip and external OTG port share a route. Verify the safe-to-remove confirmation before unplugging. Never unplug the system card while the device is running.
- The storage dialog schedules a reset of this base's writable system layer at the next launch, following confirmation. Back up files kept outside your home. The home folder and media survive. Uninstalling a Gizlet keeps its saves.

## How it starts

1. The host mounts the image, applies the ordinary app credentials, enforces resource limits and prepares a subordinate ID map. The native entry verifies the scope and its limits. It starts the controller helper and the shared Weston DRM/GL compositor outside Debian. Memory pressure is mirrored from the host into the private session.
2. The guest enters the mapped user namespace. Guest ID 1000 maps to the app's UID and GID, other IDs in 0…65535 map to 1048576 + ID. This preserves Debian system users, including `_apt`. The guest mounts its own procfs, devpts, temporary storage, the filtered media tree, render nodes, a Wayland socket, the OS audio endpoint and read-only runtimes. It detaches the old root before running guest commands.
3. The X server runs as the desktop user with a per-session authorization cookie and no TCP listener. One fullscreen rootful Xwayland window belongs to Weston. Inside it xfwm4 manages the individual X11 windows. The unprivileged XFCE session uses a new D-Bus session. The package manager talks to a separate private socket inside the guest.
4. Session, X server, compositor and controller failures trigger teardown. When the host requests a stop, the controller and Weston may exit before Debian. Their expected exits preserve the original shutdown reason. The host controls the final stop deadline and releases the screen on return. The UI, host and guest responsibilities are separate so a blocked desktop does not handle its own FN escape path.

## Build and test

Use an Apple Silicon Mac with the Xcode command line tools, or an ARM64 Linux build machine with a C toolchain, `squashfs-tools`, `uidmap` and working user namespaces with subordinate UID and GID ranges. Install Bazelisk (Bazel 9.3.3), Rust 1.100.0 with `rustup target add aarch64-unknown-linux-musl`, and Python 3.12. On macOS install `squashfs` for the image verification. Set `PYTHON` or `BAZEL` to select a different executable. The pinned [Gizlet OS build VM](https://github.com/gizlet/os/tree/main/devops/bazel/krun) runs the Debian stages. No host desktop packages are installed by the project.

| Command | Result |
| --- | --- |
| `./scripts/dev.sh test` | Rust logic, keyboard, UI, image lock and package tests |
| `./scripts/dev.sh build` | Static ARM64 entry and the Debian image with metadata |
| `./scripts/dev.sh screenshots` | Start the image in Xvfb and update the Store captures |
| `./scripts/dev.sh package` | Build a native handheld `.gzl` in `dist/` |
| `./scripts/dev.sh sources` | Check and bundle the corresponding source files and notices |
| `./scripts/dev.sh run` | Start the installed package through the handheld's Gizlet OS supervisor |
| `./scripts/ci.sh` | Test, build, read the package back, verify the package database and capture the UI |

`src/host.rs` monitors the session. `src/mounts.rs` implements the guest filesystem, `src/session.rs` runs X11, `src/admin.rs` manages package requests and `src/pad` maps the controls. `desktop/overlay/` holds the Xfce configuration, input, storage and status tools. `debian/` and `bazel/` assemble the image from the pinned distribution. `scripts/update_lock.py` updates the closure after the snapshot, signed index digest and package list are reviewed. `scripts/rust_notices.py` regenerates Rust notices.

Pull requests validate the app. Each push to `main` publishes a development release after CI. A matching `v<version>` tag on `main` publishes stable. Verify both the release and the matching device installation response in the [Store](https://gizlet.io/github.com/gizlet/xfce).

## License

Original code is [MIT](LICENSE). See [notices](NOTICE.md), [Rust dependencies](THIRD_PARTY.txt) and [artwork credits](ASSETS.md). The bundled Debian packages retain their own licenses.

## ARM64 integration checks

The optional `scripts/guest-smoke.sh` test uses a separate, non-initial user namespace with an ephemeral filesystem and no network. It needs a Linux builder with user namespaces, the delegated range 524288–1724287 for both UID and GID, util-linux 2.39+, unsquashfs, procps and enough memory for the temporary filesystem. It refuses real host root. Run the test with the unmodified desktop image, a static `guest_probe` built using `cargo build --locked --example guest_probe --target aarch64-unknown-linux-musl`, and the [Debian ARM64 less package](https://deb.debian.org/debian/pool/main/l/less/less_668-1_arm64.deb). The test verifies the package hash and checks that the login user can install and remove software across two sessions without changing the host package database. It uses the Launcher's `0077` umask and reopens layers with `0700` and `0770` roots to exercise upgrades. It checks all six shared folders with the host group permissions, confirms a Debian reset preserves home and shared files, and checks that an undersized data partition prevents startup. The helper is excluded from the Store package.

For a headless display check append the official Runtime 1 SquashFS and the Westonpack SquashFS as the fourth and fifth arguments. For hardware validation, follow [the Gizlet OS desktop test plan](https://github.com/gizlet/os/blob/main/launcher/DESKTOP.md) with the actual release, an ordinary profile and a 1 GB handheld. Record both graphics renderers, input, panel pressure notices, user-initiated FN exits, host recovery, persisted software, removable storage and controller hotplug. A successful headless test only covers the software path.
