import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import context_model_evaluation as evaluation  # noqa: E402


def envelope(field, entries):
    size = len(json.dumps(entries, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    return {field: entries, "bytes": size, "metadata": {"bytes": 10}}


class ContextEvaluationTests(unittest.TestCase):
    def test_both_arms_preserve_utf8_entries_and_optional_metadata(self):
        path = "src/ตัวอย่าง.rs"
        for arm, field, entries in [
            ("bounded_search", "snippets", [{"path": path, "excerpt": "café\n"}]),
            ("module_map", "modules", [
                {"conventional_path_candidates": [path]},
                {"conventional_path_candidates": None},
                {"declared_in": "src/lib.rs"},
            ]),
        ]:
            with self.subTest(arm=arm):
                context = envelope(field, entries)
                raw = json.dumps(context, indent=2)
                checked = evaluation._checked_context(raw, arm, context["bytes"])
                self.assertEqual(checked, context)
                metrics = evaluation.retrieval_metrics(checked, {"gold_paths": [path]})
                self.assertEqual(metrics["context_bytes"], context["bytes"])
                self.assertEqual(metrics["gold_path_recall"], 1)
                with self.assertRaisesRegex(RuntimeError, "configured context budget"):
                    evaluation._checked_context(raw, arm, context["bytes"] - 1)

    def test_invalid_accounting_stops_before_metrics_without_echoing_context(self):
        marker = "private-evaluation-marker"
        valid = envelope("snippets", [{"path": marker}])
        for candidate in [
            envelope("modules", []),
            dict(valid, modules=[]),
            dict(valid, bytes=valid["bytes"] + 1),
            dict(valid, bytes=True),
            dict(valid, bytes=float(valid["bytes"])),
            envelope("snippets", [{"path": []}]),
            envelope("snippets", [{"path": marker, "excerpt": "a" * 4096}]),
            dict(valid, metadata="b" * 8192),
        ]:
            with patch.object(evaluation.subprocess, "run") as run:
                run.return_value.returncode = 0
                run.return_value.stdout = json.dumps(candidate)
                with self.assertRaisesRegex(RuntimeError, "^context preflight returned invalid context$"):
                    evaluation.read_context(Path("unused"), ROOT, "goal", "bounded_search", {})

    def test_accounting_fields_are_single_assignment_only_at_the_root(self):
        for name in ["bytes", "snippets", "modules"]:
            fields = evaluation._ContextFields([(name, 1), (name, 2)])
            self.assertTrue(fields.repeated)
        self.assertFalse(evaluation._ContextFields([("metadata", fields)]).repeated)

    def test_candidate_paths_must_be_a_list_not_a_string(self):
        context = envelope("modules", [{"conventional_path_candidates": "src/lib.rs"}])
        with self.assertRaisesRegex(RuntimeError, "invalid context"):
            evaluation._checked_context(json.dumps(context), "module_map", 4096)


if __name__ == "__main__":
    unittest.main()
