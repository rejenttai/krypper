"""Replay real ConPTY cursor deltas without requiring Windows in unit CI."""
import importlib.util
from pathlib import Path
import unittest


spec = importlib.util.spec_from_file_location(
    "conpty", Path(__file__).resolve().parents[1] / "scripts" / "smoke-tui-conpty.py"
)
conpty = importlib.util.module_from_spec(spec)
spec.loader.exec_module(conpty)


class StatusScreenTests(unittest.TestCase):
    def test_cancelled_retains_an_unchanged_cell_across_fragmented_csi(self):
        screen = conpty.StatusScreen(80, 24)
        screen.feed(b"\x1b[23;11Hrunning")
        running = screen.find_fresh("running", 0)
        self.assertIsNotNone(running)
        screen.feed(b"\x1b[23;11Hca\x1b[1")
        self.assertIsNone(screen.find_fresh("cancelled", running))
        screen.feed(b"Ccelled\x1b[1C\xc2\xb7 Esc exits")
        cancelled = screen.find_fresh("cancelled", running)
        self.assertIsNotNone(cancelled)
        self.assertIsNone(screen.find_fresh("cancelled", cancelled))
        self.assertIsNone(screen.find_fresh("running", running))

    def test_cursor_movement_does_not_join_text_from_different_cells(self):
        screen = conpty.StatusScreen(32, 9)
        screen.feed(b"\x1b[2;1Hca\x1b[3;1Hncelled")
        self.assertIsNone(screen.find_fresh("cancelled", 0))


if __name__ == "__main__":
    unittest.main()
