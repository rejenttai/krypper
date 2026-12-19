import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from opentui_elf_link_evidence import inspect


@unittest.skipUnless(sys.platform.startswith("linux") and all(shutil.which(tool) for tool in
                     ("cc", "ar", "nm", "ld.bfd")), "requires GNU Linux linker tools")
class LinkWitness(unittest.TestCase):
    def test_live_discarded_and_mismatched_members(self):
        with tempfile.TemporaryDirectory() as work:
            root = pathlib.Path(work)

            def run(*args):
                subprocess.run(args, cwd=root, check=True, capture_output=True)

            (root / "webp_dec.c").write_text("int WebPGetInfo(void) { return 42; }\n")
            (root / "main.c").write_text("extern int WebPGetInfo(void); int main(void) { return WebPGetInfo() != 42; }\n")
            run("cc", "-ffunction-sections", "-c", "webp_dec.c")
            run("ar", "rcs", "libopentui.a", "webp_dec.o")
            rlib = "librejentt_opentui_sys_no_video-0123abcd.rlib"
            run("ar", "rcs", rlib, "webp_dec.o")
            run("cc", "-fuse-ld=bfd", "main.c", rlib, "-Wl,--gc-sections,-Map,live.map", "-o", "live")

            def witnesses(stem):
                return inspect(root / (stem + ".map"), root / "libopentui.a", root / stem,
                               link_cwd=root)["witnesses"]

            self.assertEqual([w["notice"] for w in witnesses("live")], ["LICENSE-LIBWEBP"])

            (root / "dead.c").write_text("int main(void) { return 0; }\n")
            run("cc", "-fuse-ld=bfd", "dead.c", "-Wl,--whole-archive", rlib,
                "-Wl,--no-whole-archive,--gc-sections,-Map,dead.map", "-o", "dead")
            self.assertEqual(witnesses("dead"), [])

            (root / "webp_dec.c").write_text("int WebPGetInfo(void) { return 13; }\n")
            run("cc", "-ffunction-sections", "-c", "webp_dec.c")
            run("ar", "rcs", "libopentui.a", "webp_dec.o")
            self.assertEqual(witnesses("live"), [])

            (root / "live.map").write_text("not a GNU map\n")
            with self.assertRaisesRegex(ValueError, "GNU ld"):
                witnesses("live")
