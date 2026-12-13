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
    def send(self, payload, checks=None, comments=(), *, pr=PR, associated=()):
        writes = []

        def call(path, data=None):
            if path == "/pulls/9":
                return pr
            if path == f"/commits/{HEAD}/pulls?per_page=100":
                return associated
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


    def test_exact_main_merge_push_signals_on_the_closed_pr(self):
        pr = {**PR, "state": "closed", "merged": True, "merge_commit_sha": HEAD,
              "head": {"repo": {"id": REPO}, "sha": "b" * 40}}
        payload = event(event="push", head_branch="main", pull_requests=[{"number": 99}])
        for conclusion, expected in (("success", "passed"), ("failure", "failed"),
                                     ("cancelled", "not-passed")):
            with self.subTest(conclusion=conclusion):
                checks = [c for c in check_runs() if c["name"] != "CodeQL"]
                checks[0]["conclusion"] = conclusion
                body, = self.send(payload, checks, pr=pr, associated=[{"number": 9}])
                self.assertEqual(
                    body.splitlines()[0],
                    f"<!-- rejentt-post-merge-ci-signal:v1 {HEAD} {expected} -->",
                )
                self.assertEqual(self.send(
                    payload, checks, pr=pr, associated=[{"number": 9}],
                    comments=[{"user": {"login": "github-actions[bot]"}, "body": body}],
                ), [])

    def test_post_merge_does_not_signal_until_exact_checks_are_terminal(self):
        pr = {**PR, "state": "closed", "merged": True, "merge_commit_sha": HEAD}
        checks = check_runs()
        checks[0].update(status="in_progress", conclusion=None)
        self.assertEqual(self.send(event(event="push", head_branch="main"), checks, pr=pr,
                                   associated=[{"number": 9}]), [])

    def test_noncanonical_push_does_not_post_a_signal(self):
        pr = {**PR, "state": "closed", "merged": True, "merge_commit_sha": HEAD}
        for fields in ({"head_branch": "topic"}, {"path": ".github/workflows/unrelated.yml"},
                       {"head_repository": {"id": 2}}, {"status": "in_progress"}):
            with self.subTest(fields=fields):
                self.assertEqual(self.send(event(**{
                    "event": "push", "head_branch": "main", **fields,
                }), check_runs(), pr=pr, associated=[{"number": 9}]), [])
        for association, candidate in (
            ([], pr), ([{"number": 9}], PR),
            ([{"number": 9}], {**pr, "merged": False}),
            ([{"number": 9}], {**pr, "merge_commit_sha": "b" * 40}),
            ([{"number": 9}], {**pr, "head": {"repo": {"id": 2}, "sha": HEAD}}),
        ):
            with self.subTest(association=association, candidate=candidate):
                self.assertEqual(self.send(event(event="push", head_branch="main"), check_runs(),
                                           pr=candidate, associated=association), [])


if __name__ == "__main__":
    unittest.main()
