"""Exercise the default-branch signal producer without a GitHub token or network."""

from pathlib import Path
from textwrap import dedent
import unittest


ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/ci-completion-signal.yml"
source = dedent(WORKFLOW.read_text(encoding="utf-8").split("        run: |\n", 1)[1])
MODULE = {"__name__": "ci_signal_fixture"}
exec(compile(source, str(WORKFLOW), "exec"), MODULE)

HEAD = "a" * 40
REPO = 1434466687
PR = {
    "state": "open",
    "base": {"ref": "main", "repo": {"id": REPO}},
    "head": {"repo": {"id": REPO}, "sha": HEAD},
}


def event(name="Verify", conclusion="success", **fields):
    return {
        "action": "completed",
        "workflow_run": {
            "name": name,
            "path": f".github/workflows/{name.lower()}.yml",
            "status": "completed",
            "conclusion": conclusion,
            "event": "pull_request",
            "head_repository": {"id": REPO},
            "head_sha": HEAD,
            "pull_requests": [{"number": 9}],
            **fields,
        },
    }


def check_runs():
    return [
        {
            "head_sha": HEAD,
            "name": name,
            "app": {"slug": slug},
            "id": identifier,
            "status": "completed",
            "conclusion": "success",
        }
        for identifier, (name, slug) in enumerate(MODULE["CHECKS"].items(), 1)
    ]


class SignalTests(unittest.TestCase):
    def send(self, payload, checks=None, comments=()):
        writes = []

        def call(path, data=None):
            if path == "/pulls/9":
                return PR
            if path == "/issues/9/comments?per_page=100&page=1":
                return comments
            if path == "/issues/9/comments":
                writes.append(data["body"])
                return {}
            if path.startswith(f"/commits/{HEAD}/check-runs") and checks is not None:
                return {"total_count": len(checks), "check_runs": checks}
            self.fail(f"Unexpected API call: {path}")

        MODULE["send_signal"](call, payload, REPO, wait=lambda _: None)
        return writes

    def test_ci_can_pass_without_a_path_filtered_audit(self):
        body, = self.send(event(), check_runs())
        self.assertEqual(body.splitlines()[0], f"<!-- rejentt-ci-signal:v1 {HEAD} passed -->")

    def test_missing_or_untrusted_ci_check_cannot_certify_head(self):
        checks = check_runs()
        checks[0]["app"]["slug"] = "unexpected-app"
        self.assertEqual(self.send(event(), checks), [])

    def test_audit_emits_its_own_terminal_result(self):
        for conclusion, expected in (
            ("success", "passed"),
            ("failure", "failed"),
            ("cancelled", "not-passed"),
        ):
            with self.subTest(conclusion=conclusion):
                body, = self.send(event("Audit", conclusion))
                self.assertEqual(
                    body.splitlines()[0], f"<!-- rejentt-audit-signal:v1 {HEAD} {expected} -->"
                )

    def test_audit_with_wrong_path_or_non_pr_or_fork_event_is_ignored(self):
        for fields in (
            {"path": ".github/workflows/unrelated.yml"},
            {"event": "push"},
            {"head_repository": {"id": 2}},
            {"head_sha": "b" * 40},
        ):
            with self.subTest(fields=fields):
                self.assertEqual(self.send(event("Audit", **fields)), [])

    def test_duplicate_authenticated_audit_comment_is_not_posted_again(self):
        payload = event("Audit")
        body, = self.send(payload)
        existing = {"user": {"login": "github-actions[bot]"}, "body": body}
        self.assertEqual(self.send(payload, comments=[existing]), [])


if __name__ == "__main__":
    unittest.main()
