"""Classify a checked-out PR merge candidate for the Check workflow."""

import re
import subprocess
import sys


AUDITED_PATH = b"benchmarks/correction-reuse-v1/win11-12900k/README.md"
MODES_BY_STATUS = {
    b"A": (b"000000", b"100644"),
    b"D": (b"100644", b"000000"),
    b"M": (b"100644", b"100644"),
}


def is_object_id(value: bytes, width: int) -> bool:
    return len(value) == width and re.fullmatch(rb"[0-9a-f]+", value) is not None


def is_prose_diff(raw: bytes, width: int) -> bool:
    # A tree diff can report the single audited path at most once.
    fields = raw.split(b"\0", 2)
    if len(fields) != 3 or fields[1] != AUDITED_PATH or fields[2] != b"":
        return False

    header = fields[0]
    parts = header[1:].split(b" ")
    if not header.startswith(b":") or len(parts) != 5:
        return False

    old_mode, new_mode, old_id, new_id, status = parts
    if MODES_BY_STATUS.get(status) != (old_mode, new_mode):
        return False
    if not (is_object_id(old_id, width) and is_object_id(new_id, width)):
        return False

    zero = b"0" * width
    return (
        (old_id == zero) == (old_mode == b"000000")
        and (new_id == zero) == (new_mode == b"000000")
        and old_id != new_id
    )


def git(*args: str) -> bytes:
    return subprocess.run(
        ["git", "--no-replace-objects", *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=True,
    ).stdout


def diff(old: bytes, new: bytes) -> bytes:
    return git(
        "diff",
        "--raw",
        "-z",
        "--no-abbrev",
        "--no-renames",
        "--no-relative",
        "--no-ext-diff",
        "--ignore-submodules=none",
        old.decode("ascii"),
        new.decode("ascii"),
        "--",
    )


def classify(args: list[str]) -> tuple[str, str]:
    if args and args[0] != "pull_request":
        return "full", "non-pr-event"
    if len(args) != 4:
        return "full", "invalid-input"

    try:
        return classify_pull_request(args[1:])
    except (OSError, subprocess.CalledProcessError):
        return "full", "git-error"


def classify_pull_request(revisions: list[str]) -> tuple[str, str]:
    if git("rev-parse", "--is-shallow-repository") != b"false\n":
        return "full", "incomplete-history"

    width = {b"sha1\n": 40, b"sha256\n": 64}.get(git("rev-parse", "--show-object-format"))
    if width is None:
        return "full", "unknown-object-format"
    if any(not revision.isascii() for revision in revisions):
        return "full", "invalid-input"
    ids = [revision.lower().encode("ascii") for revision in revisions]
    if any(not is_object_id(oid, width) for oid in ids):
        return "full", "invalid-input"

    for oid in ids:
        if git("rev-parse", "--verify", oid.decode("ascii") + "^{commit}") != oid + b"\n":
            return "full", "invalid-input"

    candidate, base, head = ids
    if git("rev-parse", "--verify", "HEAD") != candidate + b"\n":
        return "full", "candidate-mismatch"

    expected_parents = b" ".join((candidate, base, head)) + b"\n"
    if git("rev-list", "--parents", "--max-count=1", "HEAD") != expected_parents:
        return "full", "parent-mismatch"

    merge_base = git("merge-base", "--all", base.decode("ascii"), head.decode("ascii"))
    if not merge_base.endswith(b"\n") or not is_object_id(merge_base[:-1], width):
        return "full", "ambiguous-merge-base"

    if not is_prose_diff(diff(merge_base[:-1], head), width):
        return "full", "pr-diff-not-prose"
    if not is_prose_diff(diff(base, candidate), width):
        return "full", "merged-diff-not-prose"
    return "prose-only", "audited-prose-only"


if __name__ == "__main__":
    mode, reason = classify(sys.argv[1:])
    print(mode)
    print(reason, file=sys.stderr)
