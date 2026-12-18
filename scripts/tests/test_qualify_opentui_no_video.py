import importlib.util
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location(
    "qualification", Path(__file__).resolve().parents[1] / "qualify-opentui-no-video.py"
)
Q = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(Q)


class NativeQualificationTest(unittest.TestCase):
    def test_archive_member_check(self):
        Q.check_members("video-shim.o\ncontext.o\n")
        for members in ("", "cache/ffmpeg/objects/a.o", r"cache\FFmpeg\objects\a.obj", "libavcodec.a"):
            with self.subTest(members=members), self.assertRaises(ValueError):
                Q.check_members(members)

    def test_digest_rejects_a_replacement(self):
        with tempfile.TemporaryDirectory() as path:
            archive = Path(path) / "candidate"
            archive.write_bytes(b"first")
            digest = Q.digest(archive)
            Q.verify(archive, digest)
            archive.write_bytes(b"second")
            with self.assertRaises(ValueError):
                Q.verify(archive, digest)


if __name__ == "__main__":
    unittest.main()
