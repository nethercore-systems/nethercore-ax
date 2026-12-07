import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from classify_pr import is_prose_diff


SCRIPT = Path(__file__).with_name("classify_pr.py").resolve()
README = "benchmarks/correction-reuse-v1/win11-12900k/README.md"
UNLISTED = "other prose.md"


class RawDiffTests(unittest.TestCase):
    def test_accepts_complete_regular_file_records(self):
        zero, old, new = b"0" * 40, b"1" * 40, b"2" * 40
        for modes, ids, status in (
            (b"000000 100644", (zero, new), b"A"),
            (b"100644 000000", (old, zero), b"D"),
            (b"100644 100644", (old, new), b"M"),
        ):
            with self.subTest(status=status):
                raw = b":" + b" ".join((modes, *ids, status))
                self.assertTrue(is_prose_diff(raw + b"\0" + README.encode() + b"\0", 40))

    def test_rejects_malformed_ineligible_and_incomplete_records(self):
        path = README.encode()
        header = b":100644 100644 " + b"1" * 40 + b" " + b"2" * 40 + b" M"
        good = header + b"\0" + path + b"\0"
        for raw in (
            b"",
            good[:-1],
            good + b"\0",
            good + good,
            good.replace(b"1" * 40, b"1" * 39),
            good.replace(b"1" * 40, b"0" * 40),
            good.replace(b"1" * 40, b"x" * 40),
            good.replace(b"100644", b"100755", 1),
            good.replace(b" M\0", b" R100\0"),
            good.replace(b" M\0", b" T\0"),
            good.replace(path, path + b" "),
            good.replace(path, path + b"\t\n"),
            header + b"\t" + path + b"\0",
            good + header + b"\0",
        ):
            with self.subTest(raw=raw):
                self.assertFalse(is_prose_diff(raw, 40))


class ClassifierTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name)
        self.git("init", "-q", "-b", "base")
        self.git("config", "user.name", "Classifier Test")
        self.git("config", "user.email", "classifier@example.invalid")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.filemode", "false")
        self.write(README, "initial prose\n")
        self.write(UNLISTED, "initial unlisted prose\n")
        self.base = self.commit("initial tree")
        self.git("switch", "-q", "-c", "feature")

    def git(self, *args):
        return subprocess.run(
            ["git", *args], cwd=self.repo, check=True, capture_output=True, text=True
        ).stdout.strip()

    def write(self, name, contents):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents, encoding="utf-8")

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-qm", message)
        return self.git("rev-parse", "HEAD")

    def merge_candidate(self):
        head = self.git("rev-parse", "feature")
        self.git("switch", "-q", "base")
        self.git("merge", "-q", "--no-ff", "-m", "candidate", head)
        return self.git("rev-parse", "HEAD"), self.base, head

    def classify(self, *args, expected, reason, cwd=None):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            cwd=cwd or self.repo,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.stdout, expected + "\n")
        self.assertEqual(result.stderr, reason + "\n")

    def edit_readme(self):
        self.write(README, "revised prose\n")
        self.commit("revise audited prose")

    def assert_full_change(self):
        self.commit("change proposed tree")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="full", reason="pr-diff-not-prose",
        )

    def test_audited_edit(self):
        self.edit_readme()
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="prose-only", reason="audited-prose-only",
        )

    def test_audited_deletion(self):
        (self.repo / README).unlink()
        self.commit("delete audited prose")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="prose-only", reason="audited-prose-only",
        )

    def test_audited_addition(self):
        self.git("switch", "-q", "base")
        (self.repo / README).unlink()
        self.base = self.commit("remove audited prose from base")
        self.git("switch", "-q", "-C", "feature")
        self.write(README, "new audited prose\n")
        self.commit("add audited prose")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="prose-only", reason="audited-prose-only",
        )

    def test_mixed_change(self):
        self.write(README, "revised prose\n")
        self.write("input.luau", "return 1\n")
        self.assert_full_change()

    def test_unlisted_markdown_edit(self):
        self.write(UNLISTED, "revised unlisted prose\n")
        self.assert_full_change()

    def test_relative_diff_config_cannot_hide_repo_path_prefix(self):
        self.git("config", "diff.relative", "true")
        self.write("nested/" + README, "unlisted lookalike prose\n")
        self.commit("add unlisted lookalike")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="full", reason="pr-diff-not-prose", cwd=self.repo / "nested",
        )

    def test_unlisted_deletion(self):
        (self.repo / UNLISTED).unlink()
        self.assert_full_change()

    def test_rename_to_audited_path(self):
        self.git("mv", "-f", UNLISTED, README)
        self.assert_full_change()

    def test_rename_from_audited_path(self):
        self.git("mv", README, "relocated.md")
        self.assert_full_change()

    def test_audited_executable_mode(self):
        self.git("update-index", "--chmod=+x", README)
        self.git("commit", "-qm", "mark audited path executable")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="full", reason="pr-diff-not-prose",
        )

    def test_empty_pr_side(self):
        self.git("commit", "--allow-empty", "-qm", "empty PR")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="full", reason="pr-diff-not-prose",
        )

    def test_empty_merged_side(self):
        self.edit_readme()
        self.git("switch", "-q", "base")
        self.base = self.commit_matching_feature_file(README, "revised prose\n")
        self.classify(
            "pull_request", *self.merge_candidate(),
            expected="full", reason="merged-diff-not-prose",
        )

    def commit_matching_feature_file(self, path, contents):
        self.write(path, contents)
        return self.commit("independent edit on base")

    def test_merged_delta_cannot_hide_unlisted_pr_change(self):
        self.write(README, "revised prose\n")
        self.write(UNLISTED, "matching edit\n")
        self.commit("edit audited and unlisted prose")
        self.git("switch", "-q", "base")
        self.base = self.commit_matching_feature_file(UNLISTED, "matching edit\n")
        candidate, base, head = self.merge_candidate()
        self.assertEqual(self.git("diff", "--name-only", base, candidate), README)
        self.classify(
            "pull_request", candidate, base, head,
            expected="full", reason="pr-diff-not-prose",
        )

    def test_merged_delta_must_also_be_audited(self):
        self.edit_readme()
        _, base, head = self.merge_candidate()
        self.write(UNLISTED, "edit only in candidate\n")
        self.git("add", "-A")
        self.git("commit", "--amend", "--no-edit", "-q")
        self.classify(
            "pull_request", self.git("rev-parse", "HEAD"), base, head,
            expected="full", reason="merged-diff-not-prose",
        )

    def test_candidate_and_ordered_parents_must_match(self):
        self.edit_readme()
        candidate, base, head = self.merge_candidate()
        for args, reason in (
            ((head, base, head), "candidate-mismatch"),
            ((candidate, head, base), "parent-mismatch"),
            ((candidate, base, candidate), "parent-mismatch"),
        ):
            with self.subTest(args=args):
                self.classify("pull_request", *args, expected="full", reason=reason)
        self.git("switch", "-q", "feature")
        self.classify(
            "pull_request", head, base, head, expected="full", reason="parent-mismatch"
        )

    def test_ambiguous_merge_base(self):
        self.edit_readme()
        feature = self.git("rev-parse", "HEAD")
        tree = self.git("rev-parse", "HEAD^{tree}")
        self.git("switch", "-q", "base")
        base = self.commit_matching_feature_file(UNLISTED, "independent base edit\n")
        left = self.git("commit-tree", tree, "-p", base, "-p", feature, "-m", "left")
        right = self.git("commit-tree", tree, "-p", feature, "-p", base, "-m", "right")
        candidate = self.git("commit-tree", tree, "-p", left, "-p", right, "-m", "merge")
        self.git("switch", "-q", "--detach", candidate)
        self.classify(
            "pull_request", candidate, left, right,
            expected="full", reason="ambiguous-merge-base",
        )

    def test_missing_or_abbreviated_revision(self):
        self.edit_readme()
        candidate, base, head = self.merge_candidate()
        self.classify(
            "pull_request", candidate, base, expected="full", reason="invalid-input"
        )
        self.classify(
            "pull_request", candidate[:8], base, head,
            expected="full", reason="invalid-input",
        )
        self.classify(
            "pull_request", candidate, "f" * 40, head,
            expected="full", reason="git-error",
        )

    def test_shallow_checkout(self):
        self.edit_readme()
        args = self.merge_candidate()
        with tempfile.TemporaryDirectory() as temp:
            subprocess.run(
                ["git", "clone", "-q", "--no-local", "--depth=1", str(self.repo), temp], check=True
            )
            self.classify(
                "pull_request", *args, expected="full", reason="incomplete-history", cwd=temp
            )

    def test_git_command_failure_has_fixed_diagnostic(self):
        self.edit_readme()
        args = self.merge_candidate()
        with tempfile.TemporaryDirectory() as temp:
            self.classify("pull_request", *args, expected="full", reason="git-error", cwd=temp)

    def test_non_pr_events_always_run_full(self):
        self.edit_readme()
        args = self.merge_candidate()
        for event in ("push", "workflow_dispatch", "pull_request_target"):
            with self.subTest(event=event):
                self.classify(event, *args, expected="full", reason="non-pr-event")


if __name__ == "__main__":
    unittest.main()
