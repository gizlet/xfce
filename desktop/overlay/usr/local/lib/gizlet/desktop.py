"""Keep GTK out of session setup and hotplug updates."""
import os
from pathlib import Path
import sys
from time import monotonic

import session


def main(action):
    if action in ('prepare', 'refresh'):
        runtime = Path(os.environ['XDG_RUNTIME_DIR'])
        if action == 'prepare':
            session.prepare(runtime)
        elif session.refresh_volumes(runtime):
            # A short, non-modal notice using Genmon's existing timer.
            session.write_private(runtime / 'gizlet-detached', f'{int(monotonic()) + 6}\n'.encode())
        return
    if action not in ('storage', 'logout'):
        raise SystemExit('Usage: gizlet-desktop [storage|logout]')
    import dialog
    dialog.display(action)


if __name__ == '__main__':
    main(sys.argv[1] if len(sys.argv) > 1 else 'storage')
