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

    def test_draft_fragmented_by_style_and_frame_boundaries_matches_visible_text(self):
        output = conpty.Output(32, 9, replay_screen=True)
        output.chunks.put_nowait(b"\x1b[7;6Hse\x1b[?2026h")
        output.chunks.put_nowait(b"\x1b[?2026l\x1b[m\x1b[38;5;254mconddraft")
        output.expect(b"seconddraft")
        with self.assertRaisesRegex(AssertionError, "did not show"):
            output.expect(b"seconddraft", timeout=0)

    def test_combining_mark_is_kept_with_its_terminal_cell(self):
        output = conpty.Output(32, 9, replay_screen=True)
        output.chunks.put_nowait("\x1b[8;5HQLก".encode("utf-8"))
        output.chunks.put_nowait("\x1b[38;5;254m้R".encode("utf-8"))
        output.expect("QLก้R".encode("utf-8"))

    def test_raw_probe_keeps_diagnostic_bytes(self):
        output = conpty.Output(32, 9, replay_screen=True)
        output.chunks.put_nowait(b"base:0000:1:00000000\r\nbase-probe-done")
        self.assertIn(b"base:0000:1:00000000", output.expect(b"base-probe-done", raw=True))

    def test_cursor_movement_does_not_join_text_from_different_cells(self):
        screen = conpty.StatusScreen(32, 9)
        screen.feed(b"\x1b[2;1Hca\x1b[3;1Hncelled")
        self.assertIsNone(screen.find_fresh("cancelled", 0))


if __name__ == "__main__":
    unittest.main()
