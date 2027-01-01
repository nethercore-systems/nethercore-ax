"""Offline controls for the pinned conformance manifest and verifier."""
import copy
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

import luau_conformance as lc


def synthetic_corpus():
    return {
        "luau-test/tests/conformance/a.luau": b"return 'OK'\n",
        "luau-test/tests/conformance/b.luau": b"assert(true)\nreturn 'OK'\n",
        "luau-test/tests/Conformance.test.cpp": b'TEST_CASE("A") { runConformance("a.luau"); }\n'
                                                b'TEST_CASE("B") { runConformance("b.luau"); }\n',
    }


def corpus_manifest(files):
    a = files["luau-test/tests/conformance/a.luau"]
    b = files["luau-test/tests/conformance/b.luau"]
    return {
        "upstream": {"archive": {"root": "luau-test"}},
        "corpus": {
            "cases": [
                {"id": "a.luau", "sha256": lc.sha256(a), "bytes": len(a), "lines": 1,
                 "class": "unmodified_guest_compatible", "reason": "whole script granted",
                 "upstream_test": "A", "upstream_setup": []},
                {"id": "b.luau", "sha256": lc.sha256(b), "bytes": len(b), "lines": 2,
                 "class": "upstream_only", "reason": "harness-only setup", "upstream_test": "B",
                 "upstream_setup": []},
            ]
        },
        "shared_fragments": [],
    }


class ConformanceManifest(unittest.TestCase):
    def test_tracked_manifest_fixture_and_notices(self):
        manifest = lc.load_manifest(lc.manifest_path())
        by_id, counts = lc.validate_manifest(manifest)
        self.assertEqual(len(by_id), 57)
        self.assertEqual(sum(counts.values()), 57)
        self.assertEqual(counts, {
            "unmodified_guest_compatible": 2,
            "shared_semantic_fragment": 2,
            "upstream_only": 39,
            "expected_ax_rejection": 14,
        })
        self.assertEqual({c["id"] for c in by_id.values() if c["class"] == "shared_semantic_fragment"},
                         {"basic.luau", "closure.luau"})
        fragment = manifest["shared_fragments"][0]
        self.assertEqual(fragment["id"], "arithmetic_closure")
        self.assertEqual([s["case"] for s in fragment["upstream_slices"]], ["basic.luau", "closure.luau"])
        lc.verify_fixture(manifest)
        lc.verify_notices(manifest)

    def test_manifest_invariants_fail_closed(self):
        original = lc.load_manifest(lc.manifest_path())
        controls = [
            ("summary mismatch", lambda m: m["corpus"]["summary"].__setitem__("upstream_only", 0), "summary"),
            ("unknown class", lambda m: m["corpus"]["cases"][0].__setitem__("class", "unknown"), "unknown class"),
            ("duplicate id", lambda m: m["corpus"]["cases"].append(copy.deepcopy(m["corpus"]["cases"][0])),
             "duplicate"),
            ("empty reason", lambda m: m["corpus"]["cases"][0].__setitem__("reason", " "), "reason"),
            ("zero expected", lambda m: m["shared_fragments"][0].__setitem__("expected", {}), "empty expected"),
            ("diagnostic text", lambda m: m["shared_fragments"][0]["expected"]["guard.errors.runtime_error.kind"]
             .__setitem__("bytes", list(b"stack traceback")), "host diagnostic"),
            ("wrong exclusions", lambda m: m["shared_fragments"][0].__setitem__("harness_only_exclusions", ["print"]),
             "harness-only"),
            ("slice wrong class", lambda m: m["shared_fragments"][0]["upstream_slices"][0].__setitem__("case", "gc.luau"),
             "not shared_semantic_fragment"),
            ("missing fixture bytes", lambda m: m["shared_fragments"][0].__setitem__("fixture_sha256", "0" * 64),
             "immutable shared fixture changed"),
        ]
        for name, mutate, message in controls:
            with self.subTest(name=name):
                manifest = copy.deepcopy(original)
                mutate(manifest)
                with self.assertRaisesRegex(lc.ConformanceError, message):
                    lc.validate_manifest(manifest)
                    lc.verify_fixture(manifest)

    def test_fixture_and_notice_file_controls(self):
        manifest = lc.load_manifest(lc.manifest_path())
        fragment = manifest["shared_fragments"][0]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / fragment["fixture"]
            path.parent.mkdir(parents=True)
            path.write_bytes((Path(lc.ROOT) / fragment["fixture"]).read_bytes())
            lc.verify_fixture(manifest, root)
            mutated = path.read_bytes() + b"\nprint('harness')\n"
            path.write_bytes(mutated)
            with self.assertRaisesRegex(lc.ConformanceError, "immutable shared fixture changed"):
                lc.verify_fixture(manifest, root)
            changed = copy.deepcopy(manifest)
            changed["shared_fragments"][0]["fixture_sha256"] = lc.sha256(mutated)
            with self.assertRaisesRegex(lc.ConformanceError, "harness-only"):
                lc.verify_fixture(changed, root)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for fragment in manifest["shared_fragments"]:
                path = root / fragment["fixture"]
                path.parent.mkdir(parents=True)
                path.write_bytes((Path(lc.ROOT) / fragment["fixture"]).read_bytes())
            for name in ("docs/luau-LICENSE.txt", "docs/luau-src-LICENSE.txt"):
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_bytes((Path(lc.ROOT) / name).read_bytes())
            lc.verify_fixture(manifest, root)
            lc.verify_notices(manifest, root)
            (root / "docs/luau-LICENSE.txt").write_text("changed", encoding="utf-8")
            with self.assertRaisesRegex(lc.ConformanceError, "license notice changed"):
                lc.verify_notices(manifest, root)


class CorpusControls(unittest.TestCase):
    def test_corpus_checks_and_negative_controls(self):
        files = synthetic_corpus()
        manifest = corpus_manifest(files)
        self.assertEqual(lc.verify_corpus(manifest, files), 2)
        extra = dict(files)
        extra["luau-test/tests/conformance/new.luau"] = b"return 'OK'\n"
        with self.assertRaisesRegex(lc.ConformanceError, "untriaged new conformance scripts"):
            lc.verify_corpus(manifest, extra)
        missing = {k: v for k, v in files.items() if not k.endswith("b.luau")}
        with self.assertRaisesRegex(lc.ConformanceError, "missing conformance scripts"):
            lc.verify_corpus(manifest, missing)
        changed = dict(files)
        changed["luau-test/tests/conformance/a.luau"] = b"return 'NO'\n"
        with self.assertRaisesRegex(lc.ConformanceError, "changed unexpectedly"):
            lc.verify_corpus(manifest, changed)
        with self.assertRaisesRegex(lc.ConformanceError, "zero conformance scripts"):
            lc.verify_corpus(manifest, {})
        zero_manifest = copy.deepcopy(manifest)
        zero_manifest["corpus"]["cases"] = []
        with self.assertRaisesRegex(lc.ConformanceError, "zero conformance scripts"):
            lc.verify_corpus(zero_manifest, files)

    def test_slice_extraction_must_match_archive_and_fixture(self):
        source = b"-- header\nassert(1 + 2 == 3)\n-- tail\nreturn 'OK'\n"
        files = {
            "luau-test/tests/conformance/a.luau": source,
            "luau-test/tests/Conformance.test.cpp": b'TEST_CASE("A") { runConformance("a.luau"); }\n',
        }
        lines = source.splitlines(keepends=True)
        slice_data = lines[1]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixture = root / "tests/fixtures/conformance/f.luau"
            fixture.parent.mkdir(parents=True)
            fixture.write_bytes(b"-- marker\n" + slice_data)
            manifest = {
                "upstream": {"archive": {"root": "luau-test"}},
                "corpus": {"cases": [{
                    "id": "a.luau", "sha256": lc.sha256(source), "bytes": len(source), "lines": 4,
                    "class": "shared_semantic_fragment", "reason": "shared slice",
                    "upstream_test": "A", "upstream_setup": [],
                }]},
                "shared_fragments": [{
                    "fixture": "tests/fixtures/conformance/f.luau",
                    "upstream_slices": [{"case": "a.luau", "start_line": 2, "end_line": 2,
                                         "sha256": lc.sha256(slice_data)}],
                }],
            }
            self.assertEqual(lc.verify_corpus(manifest, files, root), 1)
            bad = copy.deepcopy(manifest)
            bad["shared_fragments"][0]["upstream_slices"][0]["sha256"] = "0" * 64
            with self.assertRaisesRegex(lc.ConformanceError, "upstream slice changed"):
                lc.verify_corpus(bad, files, root)
            fixture.write_bytes(b"-- marker\nassert(true)\n")
            with self.assertRaisesRegex(lc.ConformanceError, "does not contain upstream slice"):
                lc.verify_corpus(manifest, files, root)


class ProvenanceControls(unittest.TestCase):
    def test_crate_provenance_and_extra_files(self):
        license_bytes = b"MIT license text\n"
        sha = "b1d1c809b3d6e0f27e37b9adf9bd46215677294f"
        manifest = {"crate": {
            "name": "luau0-src", "version": "0.24.1+luau748", "package_vcs_sha1": sha,
            "license": {"sha256": lc.sha256(license_bytes)},
            "files": 3, "matching_files": 1,
            "extra_files": ["Custom/src/lextra.cpp", "Custom/src/lflags.cpp"],
        }}
        base = "luau0-src-0.24.1+luau748/"
        files = {
            base + ".cargo_vcs_info.json": json.dumps({"git": {"sha1": sha}}).encode(),
            base + "LICENSE": license_bytes,
            base + "luau/Custom/src/lextra.cpp": b"extra1",
            base + "luau/Custom/src/lflags.cpp": b"extra2",
            base + "luau/VM/src/x.cpp": b"common",
        }
        luau = lc.verify_crate(manifest, files)
        self.assertEqual(len(luau), 3)
        for name, change, message in [
            ("vcs", lambda f: f.__setitem__(base + ".cargo_vcs_info.json", b'{"git":{"sha1":"x"}}'), "provenance"),
            ("license", lambda f: f.__setitem__(base + "LICENSE", b"other"), "license"),
            ("count", lambda f: f.pop(base + "luau/VM/src/x.cpp"), "source count"),
            ("extra", lambda f: f.__setitem__(
                base + "luau/Custom/src/other.cpp", f.pop(base + "luau/Custom/src/lflags.cpp")),
             "crate-only files"),
        ]:
            with self.subTest(name=name):
                changed = dict(files)
                change(changed)
                with self.assertRaisesRegex(lc.ConformanceError, message):
                    lc.verify_crate(manifest, changed)

    def test_upstream_source_differences_are_exact(self):
        common = b"same bytes\n"
        extra1 = b"extra1"
        extra2 = b"extra2"
        manifest = {
            "upstream": {
                "archive": {"root": "luau-test", "files": 3},
                "licenses": [{"path": "LICENSE.txt", "sha256": lc.sha256(b"license")}],
                "components": ["VM"], "component_files": 1,
            },
            "crate": {"matching_files": 1, "extra_files": ["Custom/src/lextra.cpp", "Custom/src/lflags.cpp"]},
        }
        luau = {
            "VM/src/x.cpp": common,
            "Custom/src/lextra.cpp": extra1,
            "Custom/src/lflags.cpp": extra2,
        }
        files = {
            "luau-test/VM/src/x.cpp": common,
            "luau-test/LICENSE.txt": b"license",
            "luau-test/README.md": b"docs",
        }
        diffs = lc.verify_upstream_sources(manifest, files, luau)
        self.assertEqual(diffs["identical"], 1)
        changed = dict(luau)
        changed["VM/src/x.cpp"] = b"different\n"
        with self.assertRaisesRegex(lc.ConformanceError, "differ from upstream"):
            lc.verify_upstream_sources(manifest, files, changed)
        missing = {k: v for k, v in luau.items() if k != "VM/src/x.cpp"}
        with self.assertRaisesRegex(lc.ConformanceError, "missing from crate"):
            lc.verify_upstream_sources(manifest, files, missing)


class ReferenceAndCli(unittest.TestCase):
    def test_reference_output_controls(self):
        good = ("===============================================================================\n"
                "[doctest] test cases:   317 |   317 passed | 0 failed | 0 skipped\n"
                "[doctest] assertions: 12001 | 12001 passed | 0 failed |\n"
                "[doctest] Status: SUCCESS!\n")
        self.assertEqual(lc.parse_reference_output(good), {
            "test_cases": 317, "passed": 317, "assertions": 12001,
            "assertions_passed": 12001, "skipped": 0, "status": "SUCCESS",
        })
        for name, text, status, message in [
            ("exit", good, 1, "exited 1"),
            ("empty", "", 0, "summary missing"),
            ("zero", good.replace("317", "0").replace("12001", "0"), 0, "zero tests"),
            ("failed", good.replace("0 failed", "1 failed", 1), 0, "failures"),
            ("skipped", good.replace("0 skipped", "1 skipped"), 0, "skipped 1"),
            ("assertions", good.replace("| 12001 passed", "| 12000 passed"), 0, "failures"),
        ]:
            with self.subTest(name=name), self.assertRaisesRegex(lc.ConformanceError, message):
                lc.parse_reference_output(text, status)

    def test_reference_host_counts_are_exact(self):
        manifest = lc.load_manifest(lc.manifest_path())
        windows = lc.reference_expected(manifest, "windows-x86_64")
        linux = lc.reference_expected(manifest, "linux-x86_64")
        self.assertEqual((windows["test_cases"], windows["assertions"]), (317, 12001))
        self.assertEqual((linux["test_cases"], linux["assertions"]), (317, 11999))
        self.assertIn("SharedCodeAllocator", linux["note"])
        self.assertNotIn("tolerance", linux)
        for host, config, message in [
            ("windows-x86_64", "Release", "config must be Debug"),
            ("linux-x86_64", "Release", "config must be Debug"),
            ("unknown-host", "Debug", "no pinned reference totals"),
        ]:
            with self.subTest(host=host, config=config), self.assertRaisesRegex(lc.ConformanceError, message):
                lc.reference_expected(manifest, host, config)
        with self.assertRaisesRegex(lc.ConformanceError, "exact reference host assertion totals"):
            bad = copy.deepcopy(manifest)
            bad["reference"]["verified_hosts"]["linux-x86_64"]["assertions"] = 12000
            bad["reference"]["verified_hosts"]["linux-x86_64"]["assertions_passed"] = 12000
            lc.validate_manifest(bad)

    def test_verified_bytes_use_standard_data_filter(self):
        manifest = {"upstream": {"archive": {"root": "luau-root"}}}

        def archive_bytes(members):
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode="w:gz") as archive:
                for name, data in members.items():
                    item = tarfile.TarInfo(name)
                    item.size = len(data)
                    archive.addfile(item, io.BytesIO(data))
            return stream.getvalue()

        good = archive_bytes({"luau-root/a.txt": b"A"})
        with tempfile.TemporaryDirectory() as tmp:
            source = lc.extract_verified(good, manifest, Path(tmp) / "source")
            self.assertEqual((source / "a.txt").read_bytes(), b"A")
        bad = archive_bytes({"luau-root/../../escape.txt": b"no"})
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(lc.ConformanceError, "unsafe upstream archive"):
                lc.extract_verified(bad, manifest, Path(tmp) / "source")

    def test_offline_manifest_cli_needs_no_archive_cache(self):
        script = Path(lc.ROOT) / "tools" / "luau_conformance.py"
        run = subprocess.run([sys.executable, str(script), "manifest"], cwd=lc.ROOT,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, check=False)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn("manifest ok:", run.stdout)


if __name__ == "__main__":
    unittest.main()
