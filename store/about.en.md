# Debian on your handheld

Press Start for the applications menu. Browse files in Thunar, write a note in Mousepad, or open a terminal to run Debian tools. Move and switch between real Xfce windows. This development build requires a Gizlet OS release with desktop memory protection and container user mapping. It refuses to run without them. Recovery under memory pressure on a 1 GB handheld still needs hardware qualification.

## Controls

Nudge the left stick for precise motion or push it further to cross the screen. Fine-tune with the D-pad, click or drag with A, right-click with B and scroll with the right stick. L1 and R1 switch windows. Y cancels. Press X for the on-screen keyboard, Select to change input method and R3 to move the keyboard. Pair a Bluetooth keyboard and mouse in Gizlet OS before opening the desktop.

## Files and software

On a four-partition card the six standard personal folders can exchange files with a computer through `GIZLETDATA/shared/io.gizlet.xfce`. They are shared across profiles. Use other folders in your home for private work. External storage access follows your Gizlet OS version and profile permissions.

Try `gizlet-admin apt update` followed by `gizlet-admin apt install less` in the terminal. Only install software you trust. Open storage with Ctrl+Alt+S. Confirming a reset removes system changes in this Debian layer on the next launch. Your home and shared files stay in place.

## Leaving the desktop

Save your work before you leave. Under pressure the system can close a high-memory application or end the session. Use FN and Quit to return to the Launcher. Forced exits can lose unsaved changes.

Built by Gizlet contributors with Debian, Xfce, Weston, XWayland and Gizlet device-input. Each component retains its license. Corresponding sources accompany the release on GitHub.
