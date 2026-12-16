"""Verify offline retrieval evaluation records without compiling or calling a model."""

import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import repository_map_eval as evaluation  # noqa: E402


class RepositoryMapEvaluationTest(unittest.TestCase):
    def test_timeout_is_an_unavailable_observation_and_next_run_is_retained(self):
        expected = "src/lib.rs"
        for map_mode, mode, field, entry in (
            (False, "search", "snippets", {"path": expected}),
            (True, "map", "modules", {"conventional_path_candidates": [expected]}),
        ):
            with self.subTest(mode=mode):
                entries = [entry]
                size = len(json.dumps(entries, separators=(",", ":")).encode("utf-8"))
                success = subprocess.CompletedProcess(
                    [],
                    0,
                    json.dumps(
                        {
                            field: entries,
                            "bytes": size,
                            "stale_skipped": 0,
                            "oversized_skipped": 0,
                            "truncated": False,
                        }
                    ).encode("utf-8"),
                    b"",
                )
                timeout = subprocess.TimeoutExpired(
                    ["fixture"], 180, output=b"partial output", stderr=b"partial error"
                )
                with (
                    patch.object(evaluation.subprocess, "run", side_effect=[timeout, success]) as run,
                    patch.object(
                        evaluation.time, "perf_counter_ns", side_effect=[0, 180_000_000_000, 0, 1000]
                    ),
                ):
                    args = (Path("fixture"), Path("home"), Path("workspace"), "goal", expected)
                    unavailable = evaluation.invoke(*args, map_mode)
                    completed = evaluation.invoke(*args, map_mode)
                self.assertEqual(
                    unavailable,
                    {
                        "mode": mode,
                        "available": False,
                        "error": "timeout",
                        "elapsed_us": 180_000_000,
                    },
                )
                self.assertEqual(run.call_args_list[0].kwargs["timeout"], 180)
                self.assertEqual("--repository-map" in run.call_args_list[0].args[0], map_mode)
                result = evaluation.summarize([unavailable, completed])
                self.assertEqual(result["repeats"], 2)
                self.assertEqual(result["available_runs"], 1)
                self.assertEqual(result["failed_runs"], 1)
                self.assertEqual(result["hits"], 1)
                self.assertEqual(result["avg_entry_bytes"], size)
                self.assertEqual(result["errors"], ["timeout"])


if __name__ == "__main__":
    unittest.main()
