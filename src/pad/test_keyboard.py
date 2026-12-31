"""Run with python3 src/pad/test_keyboard.py, without a display or GTK."""
import runpy
import string
import unittest
from pathlib import Path


SCRIPT = Path(__file__).resolve().parents[2] / "desktop/overlay/usr/local/libexec/gizlet-keyboard"
Layout = runpy.run_path(str(SCRIPT))["Layout"]


class KeyboardTest(unittest.TestCase):
    def test_grid_wraps_in_both_directions(self):
        layout = Layout()
        layout.row = layout.col = 0
        for move in "ul":
            self.assertEqual(layout.command(move), ())
        self.assertEqual((layout.row, layout.col), (4, 9))
        self.assertEqual(layout.command("a"), ())  # Page
        self.assertTrue(layout.symbols)
        for move in "rd":
            layout.command(move)
        self.assertEqual(layout.command("a"), ("Shift_L", "1"))

    def test_all_printable_ascii_and_labels(self):
        layout = Layout()
        self.assertEqual(set(layout.rows()[0]), set(string.digits))
        self.assertEqual(layout.command("y"), ("space",))
        printable = {" "}
        pairs = dict(zip("1234567890-=[]\\;',./`", '!@#$%^&*()_+{}|:"<>?~'))
        for symbols, shift in [(False, False), (False, True), (True, False)]:
            layout.symbols = symbols
            for row, keys in enumerate(layout.rows()):
                self.assertEqual(len(keys), 10)
                for col, key in enumerate(keys):
                    if len(key) != 1:
                        continue
                    layout.row, layout.col = row, col
                    if shift:
                        layout.command("s")
                    label = layout.glyph(key)
                    chord = layout.command("a")
                    base = chord[-1]
                    if chord[0] == "Shift_L":
                        base = pairs.get(base, base.upper())
                    self.assertEqual(base, label)
                    printable.add(base)
                    self.assertFalse(layout.mods)
        self.assertEqual(printable, {chr(code) for code in range(32, 127)})

    def test_modifiers_apply_to_just_one_chord(self):
        layout = Layout()
        layout.row, layout.col = 4, 1
        layout.command("a")  # Ctrl
        layout.command("r")
        layout.command("a")  # Alt
        layout.command("s")
        layout.row, layout.col = 1, 4
        self.assertEqual(layout.command("a"), ("Control_L", "Alt_L", "Shift_L", "t"))
        self.assertEqual(layout.command("a"), ("t",))
        layout.command("s")
        self.assertEqual(layout.command("i"), ("Control_L", "space"))
        for command, key in [("y", "space"), ("b", "BackSpace"), ("e", "Return"),
                             ("<", "Left"), (">", "Right")]:
            self.assertEqual(layout.command(command), (key,))
        self.assertEqual(layout.command("?"), ())

    def test_stdio_mode_supported_for_lazy_keyboard(self):
        source = SCRIPT.read_text(encoding="utf-8")
        self.assertIn('sys.argv[1:] == ["--stdio"]', source)
        self.assertIn("attach_stdio", source)
        self.assertIn("Gtk.main_quit()", source)


if __name__ == "__main__":
    unittest.main()
