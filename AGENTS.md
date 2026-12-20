# Gizlet Desktop

This is the ARM64 handheld Xfce desktop app. Read [README.md](README.md) for build commands, controls and the host contract. Scope the session to the ordinary app UID and keep FN under host control.

- Run `./scripts/dev.sh test` and `cargo fmt --check` before committing. Use `./scripts/dev.sh build` for the static entry and image, `./scripts/dev.sh package` for the Store bundle, `./scripts/dev.sh screenshots` for real captures and `./scripts/dev.sh run` on a compatible handheld.
- Preserve `io.gizlet.xfce`, the `lite` ARM64 package, `memory_tier` and the `runtime-westonpack` dependency. The hardware and Linux namespace requirements rule out a web package.
- The OS validates limits before handing off, then the app checks them again. Missing controls must prevent startup. Keep the Debian root ID subordinate, keep the login and host app identities paired, and test updates against old private layers. Preserve APT's package verification and `_apt` identity.
- Keep the gamepad mapping in Gizlet device-input. Never grab host keys or consume FN. Check the controller, virtual keyboard, real keyboard and pointer at 640×480 and 1024×768, in English and Simplified Chinese.
- Keep private files under `GIZLET_SAVE_DIR`. Treat `GIZLET_SHARED_DIR` as visible across profiles. Expose only the OS media tree and granted operations. Preserve user data on reset.
- Refresh both Debian locks and matching source checks when changing archive inputs. Include all notices. Refresh `THIRD_PARTY.txt` with `python3.12 scripts/rust_notices.py` after changing the Rust graph.
- Every push to main publishes a Store development release. A matching tag on main publishes stable. Keep `gizlet.toml` and `Cargo.toml` versions in sync. Update the controls, Store pages and documentation alongside behavior changes. Check hardware separately from CI before tagging a stable release.

The project uses [gizlet/skill](https://github.com/gizlet/skill/tree/a4b8e6a3474ff527400b2017a8354f121d9489f1/skills/gizlet-dev).
