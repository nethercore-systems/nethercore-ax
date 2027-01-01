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
from unittest import mock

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
                 "upstream_test": "A", "upstream_setup": [], "prepared": "draw"},
                {"id": "b.luau", "sha256": lc.sha256(b), "bytes": len(b), "lines": 2,
                 "class": "upstream_only", "reason": "harness-only setup", "upstream_test": "B",
                 "upstream_setup": [], "prepared": "not_run"},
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
        self.assertEqual(manifest["corpus"]["prepared_summary"],
                         {"not_run": 41, "init_guest_error": 4, "export_refused": 10, "draw": 2})
        self.assertEqual({c["id"] for c in by_id.values() if c["class"] == "shared_semantic_fragment"},
                         {"basic.luau", "closure.luau"})
        fragment, = manifest["shared_fragments"]
        self.assertEqual(fragment["id"], "arithmetic_closure")
        self.assertEqual([s["case"] for s in fragment["upstream_slices"]], ["basic.luau", "closure.luau"])
        lc.verify_fixture(manifest)
        lc.verify_notices(manifest)

    def test_manifest_invariants_fail_closed(self):
        original = lc.load_manifest(lc.manifest_path())
        cases = {c["id"]: c for c in original["corpus"]["cases"]}

        def swap_classes(m):
            by = {c["id"]: c for c in m["corpus"]["cases"]}
            by["assert.luau"]["class"], by["stringinterp.luau"]["class"] = (
                by["stringinterp.luau"]["class"], by["assert.luau"]["class"])

        def apicalls_as_shared(m):
            for case in m["corpus"]["cases"]:
                if case["id"] == "apicalls.luau":
                    case["class"] = "shared_semantic_fragment"
            m["corpus"]["summary"]["shared_semantic_fragment"] += 1
            m["corpus"]["summary"]["upstream_only"] -= 1

        def extra_fragment(m):
            m["shared_fragments"].append(copy.deepcopy(m["shared_fragments"][0]))

        def extra_fragment_slice(m):
            m["shared_fragments"][0]["upstream_slices"].append(
                copy.deepcopy(m["shared_fragments"][0]["upstream_slices"][0]))

        controls = [
            ("summary mismatch", lambda m: m["corpus"]["summary"].__setitem__("upstream_only", 0), "summary"),
            ("swapped classes", swap_classes, "requires prepared draw"),
            ("apicalls as shared", apicalls_as_shared, "shared cases must have exactly one slice"),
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
            ("extra fragment", extra_fragment, "exactly one shared fragment"),
            ("extra slice", extra_fragment_slice, "both upstream slices"),
            ("release config", lambda m: m["reference"].__setitem__("config", "Release"),
             "reference config must be Debug"),
            ("linked codegen", lambda m: m["linked"].__setitem__("codegen", True),
             "codegen must remain disabled"),
            ("linked vector", lambda m: m["linked"].__setitem__("vector_width", 4),
             "vector_width contradicts docs/luau-filter.json"),
            ("linked compiler", lambda m: m["linked"]["compiler"]["Game_and_probe"]
             .__setitem__("optimization_level", 2), "contradicts pinned compiler profile"),
            ("linked unknown field", lambda m: m["linked"].__setitem__("extra", 1), "linked configuration fields"),
            ("linked cxx", lambda m: m["linked"].__setitem__("cxx_standard", "c++11"), "contradicts build.rs"),
            ("host config", lambda m: m["reference"]["verified_hosts"]["linux-x86_64"]
             .__setitem__("config", "Release"), "reference runs Debug"),
        ]
        for name, mutate, message in controls:
            with self.subTest(name=name):
                manifest = copy.deepcopy(original)
                mutate(manifest)
                with self.assertRaisesRegex(lc.ConformanceError, message):
                    lc.validate_manifest(manifest)
                    lc.verify_fixture(manifest)
        self.assertEqual(cases["assert.luau"]["prepared"], "init_guest_error")
        self.assertEqual(cases["stringinterp.luau"]["prepared"], "draw")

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
        wrong_test = copy.deepcopy(manifest)
        wrong_test["corpus"]["cases"][0]["upstream_test"] = "B"
        with self.assertRaisesRegex(lc.ConformanceError, "does not bind a.luau"):
            lc.verify_corpus(wrong_test, files)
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
                    "upstream_test": "A", "upstream_setup": [], "prepared": "not_run",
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
        builder = b"pub fn build() {}\n"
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
            base + "src/lib.rs": builder,
            base + "luau/Custom/src/lextra.cpp": b"extra1",
            base + "luau/Custom/src/lflags.cpp": b"extra2",
            base + "luau/VM/src/x.cpp": b"common",
        }
        luau = lc.verify_crate(manifest, files)
        self.assertEqual(len(luau), 3)
        for name, change, message in [
            ("vcs", lambda f: f.__setitem__(base + ".cargo_vcs_info.json", b'{"git":{"sha1":"x"}}'), "provenance"),
            ("license", lambda f: f.__setitem__(base + "LICENSE", b"other"), "license"),
            ("builder", lambda f: f.pop(base + "src/lib.rs"), "builder source missing"),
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
        with tempfile.TemporaryDirectory() as tmp:
            source_dir = Path(tmp) / "luau0-src"
            (source_dir / "src").mkdir(parents=True)
            (source_dir / ".cargo_vcs_info.json").write_bytes(files[base + ".cargo_vcs_info.json"])
            (source_dir / "src/lib.rs").write_bytes(builder)
            for name, data in luau.items():
                path = source_dir / "luau" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            lc.verify_crate(manifest, files, source_dir)
            (source_dir / "src/lib.rs").write_bytes(builder + b"// drift\n")
            with self.assertRaisesRegex(lc.ConformanceError, "registry builder source differs"):
                lc.verify_crate(manifest, files, source_dir)
            (source_dir / "src/lib.rs").write_bytes(builder)
            changed = dict(files)
            changed[base + "src/lib.rs"] = builder + b"// archive drift\n"
            with self.assertRaisesRegex(lc.ConformanceError, "registry builder source differs"):
                lc.verify_crate(manifest, changed, source_dir)

    def test_compiler_configuration_controls(self):
        paths = {
            "mod_source": "src/game/mod.rs",
            "compile_source": "src/game/compile.rs",
            "baseline_source": "src/game/baseline.rs",
            "host_source": "src/host.rs",
        }
        sources = {
            key: (Path(lc.ROOT) / path).read_text(encoding="utf-8")
            for key, path in paths.items()
        }
        lc.check_compiler_configuration(**sources)
        spaced = dict(sources)
        spaced["mod_source"] = spaced["mod_source"].replace(
            "    mlua::chunk::Compiler::new()\n"
            "        .set_optimization_level(0)\n"
            "        .set_debug_level(1)\n",
            "\tmlua :: chunk :: Compiler :: new ( )\n"
            "        . set_optimization_level ( 0 )\n"
            "\t.set_debug_level( 1 )\n",
        )
        lc.check_compiler_configuration(**spaced)
        messages = {
            "mod_source": "Game compiler constructor",
            "compile_source": "Game compile chunks",
            "baseline_source": "raw baseline caller",
            "host_source": "Editor compiler",
        }
        for name, (key, old, new) in {
            "type info": ("mod_source", ".set_debug_level(1)\n",
                          ".set_debug_level(1)\n        .set_type_info_level(1)\n"),
            "coverage": ("mod_source", ".set_debug_level(1)\n",
                         ".set_debug_level(1)\n        .set_coverage_level(1)\n"),
            "vector": ("mod_source", ".set_debug_level(1)\n",
                       ".set_debug_level(1)\n        .set_vector_type(\"vector\")\n"),
            "wrong level": ("mod_source", ".set_optimization_level(0)",
                            ".set_optimization_level(2)"),
            "compile caller": ("compile_source", "let compiler = compiler();",
                               "let compiler = compiler().set_type_info_level(1);"),
            "substitute": ("compile_source", "let compiler = compiler();",
                           "let compiler = mlua::chunk::Compiler::new();"),
            "guest O2": ("compile_source", "let guest = compiler\n",
                         "let guest = compiler.set_optimization_level(2)\n"),
            "guest type info": ("compile_source", "let guest = compiler\n",
                                "let guest = compiler.set_type_info_level(1)\n"),
            "guest coverage": ("compile_source", "let guest = compiler\n",
                               "let guest = compiler.set_coverage_level(1)\n"),
            "double option": ("compile_source", "let guest = compiler\n",
                              "let guest = compiler.set_optimization_level(2)"
                              ".set_optimization_level(0)\n"),
            "wrapper clone": ("compile_source", "let wrapper = compiler.compile(wrapper)",
                              "let wrapper = compiler.clone().set_optimization_level(2)"
                              ".compile(wrapper)"),
            "shadow debug": ("compile_source", "    probe(source, &compiler);\n",
                             "    probe(source, &compiler);\n"
                             "    let compiler = compiler.set_debug_level(2);\n"),
            "shadow new": ("compile_source", "    probe(source, &compiler);\n",
                           "    probe(source, &compiler);\n"
                           "    let compiler = mlua::chunk::Compiler::new();\n"),
            "extra binding": ("compile_source", "    probe(source, &compiler);\n",
                              "    probe(source, &compiler);\n"
                              "    let spare = compiler.clone();\n"),
            "baseline caller": ("baseline_source", "compiler().compile(source).unwrap()",
                                "compiler().set_coverage_level(1).compile(source).unwrap()"),
            "editor Compiler": ("host_source", ".set_environment(env)",
                                ".set_environment(Compiler::default())"),
            "editor set_compiler": ("host_source", ".set_environment(env)",
                                    ".set_environment(env).set_compiler(Default::default())"),
            "editor direct override": ("host_source", ".set_environment(env)",
                                       ".set_environment(env).set_type_info_level(1)"),
        }.items():
            changed = dict(sources)
            changed[key] = changed[key].replace(old, new)
            with self.subTest(name=name):
                self.assertNotEqual(changed[key], sources[key], "control did not mutate source")
                with self.assertRaisesRegex(lc.ConformanceError, messages[key]):
                    lc.check_compiler_configuration(**changed)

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

    def test_resolved_chain_rejects_feature_drift_and_false_declarations(self):
        manifest = lc.load_manifest(lc.manifest_path())
        filter_data = json.loads((Path(lc.ROOT) / "docs/luau-filter.json").read_text(encoding="utf-8"))
        lock = {"package": [{"name": name, "version": pkg["version"], "checksum": pkg["checksum"]}
                            for name, pkg in filter_data["packages"].items()]}
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            packages, nodes = [], []
            for index, name in enumerate(lc.PACKAGES):
                path = root / name
                path.mkdir()
                (path / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
                package_id = f"path+file:///{name}#0.1.0"
                packages.append({"id": package_id, "name": name,
                                 "version": filter_data["packages"][name]["version"],
                                 "manifest_path": str(path / "Cargo.toml")})
                nodes.append({"id": package_id, "features": filter_data["packages"][name]["features"]})
            metadata = {"packages": packages, "resolve": {"nodes": nodes}}
            chain = lc.verify_metadata_chain(manifest, metadata, lock, filter_data)
            self.assertEqual(chain["mlua-sys"]["features"], ["luau", "luau0-src"])
            for feature in ("luau-vector4", "luau-jit", "luau-codegen"):
                drifted = copy.deepcopy(metadata)
                for package in drifted["packages"]:
                    if package["name"] in ("mlua", "mlua-sys"):
                        node = next(n for n in drifted["resolve"]["nodes"] if n["id"] == package["id"])
                        node["features"].append(feature)
                with self.subTest(feature=feature), self.assertRaisesRegex(lc.ConformanceError, "differs from docs"):
                    lc.verify_metadata_chain(manifest, drifted, lock, filter_data)
            bad_lock = copy.deepcopy(lock)
            bad_lock["package"][1]["checksum"] = "0" * 64
            with self.assertRaisesRegex(lc.ConformanceError, "differs from docs"):
                lc.verify_metadata_chain(manifest, metadata, bad_lock, filter_data)

    def test_reference_source_contradictions_and_prepared_outcomes(self):
        manifest = lc.load_manifest(lc.manifest_path())
        options = "\n".join(f'option({key} "x" {value})' for key, value in manifest["reference"]["cmake_defaults"].items())
        early = "\n".join(
            f'TEST_CASE("{name}")\n{{\n    if (!codegen || !luau_codegen_supported())\n        return;\n}}\n'
            for name in manifest["reference"]["early_return_tests"])
        root = manifest["upstream"]["archive"]["root"] + "/"
        files = {
            root + "CMakeLists.txt": (options + "\n").encode(),
            root + "tests/Conformance.test.cpp": (
                "static lua_CompileOptions defaultOptions()\n{\n"
                "    lua_CompileOptions copts = {};\n"
                "    copts.optimizationLevel = optimizationLevel;\n"
                "    copts.debugLevel = 1;\n"
                "    copts.typeInfoLevel = 1;\n"
                "    copts.vectorPrecision = LUA_VECTOR_DOUBLE;\n"
                "    return copts;\n}\n"
                "luaL_openlibs(L); collectgarbage; loadstring; luaL_sandbox(L); luaL_sandboxthread(L);\n"
                'lua_pushboolean(L, true); lua_setglobal(L, "limitedstack");\n'
                'lua_pushvalue(L, LUA_GLOBALSINDEX); lua_setfield(L, -1, "_G");\n' + early).encode(),
            root + "tests/main.cpp": b"int optimizationLevel = 1;\nbool codegen = false;\n",
        }
        lc.verify_reference_config(manifest, files)
        wrong = copy.deepcopy(manifest)
        wrong["reference"]["compile_options"]["optimization_level"] = 2
        with self.assertRaisesRegex(lc.ConformanceError, "compile options contradict"):
            lc.verify_reference_config(wrong, files)
        positive = lc.script_source("return 'OK'", True)
        negative = lc.script_source("error('x')", False)
        self.assertIn("assert(test() == \"OK\")", positive)
        self.assertNotIn("assert(test()", negative)
        refusal = b"ax-devkit: main: main.luau:89: Game does not support ^ or ^="
        self.assertEqual(lc.classify_script_outcome(1, refusal, False), "export_refused")
        self.assertEqual(lc.classify_script_outcome(1, b"note\nmain.luau:3: text\n", False),
                         "export_refused")
        for name, code, stderr, rom in [
            ("usage", 1, b"ax-devkit: usage: ax-devkit export PROJECT OUTPUT", False),
            ("crash", 2, refusal, False),
            ("blank", 1, b"", False),
            ("unrelated", 1, b"ax-devkit: project not found", False),
            ("rom", 1, refusal, True),
        ]:
            with self.subTest(name=name):
                self.assertEqual(lc.classify_script_outcome(code, stderr, rom), "unexpected")
        self.assertEqual(lc.classify_script_outcome(0, b"", False, 0), "unexpected")
        self.assertEqual(lc.classify_script_outcome(0, b"", True, 0,
                         {"result": {"outcome": {"kind": "draw"}}}), "draw")
        self.assertEqual(lc.classify_script_outcome(0, b"", True, 4, {
            "phase": "init", "reason": "guest_error", "initialized": False}), "init_guest_error")
        self.assertEqual(lc.classify_script_outcome(0, b"", True, 4, {
            "phase": "load", "reason": "guest_error", "initialized": False}), "unexpected")
        self.assertEqual(lc.classify_script_outcome(0, b"", True, 4, {
            "phase": "init", "reason": "other", "initialized": False}), "unexpected")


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
        with self.assertRaisesRegex(lc.ConformanceError, "reference config must be Debug"):
            bad = copy.deepcopy(manifest)
            bad["reference"]["config"] = "Release"
            lc.validate_manifest(bad)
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

    def test_resolve_metadata_keeps_json_stdout_separate_from_stderr(self):
        rustc_stdout = "rustc 1.90.0\nhost: x86_64-pc-windows-msvc\n"
        metadata = {"packages": [{"name": "mlua"}], "resolve": {"nodes": []}}
        calls = []

        def fake_run(args, **kwargs):
            calls.append((args, kwargs))
            if args[0] == "rustc":
                return subprocess.CompletedProcess(args, 0, rustc_stdout,
                                                   "warning: rustc progress\nhost: poisoned\n")
            return subprocess.CompletedProcess(
                args, 0, json.dumps(metadata),
                "warning: waiting for file lock on package cache\nBlocking waiting for file lock\n")

        with mock.patch.object(lc.subprocess, "run", side_effect=fake_run):
            host, parsed = lc.resolve_metadata(Path("root"))
        self.assertEqual(host, "x86_64-pc-windows-msvc")
        self.assertEqual(parsed, metadata)
        self.assertEqual(len(calls), 2)
        for _, kwargs in calls:
            self.assertEqual(kwargs["stdout"], subprocess.PIPE)
            self.assertEqual(kwargs["stderr"], subprocess.PIPE)
            self.assertEqual(kwargs["encoding"], "utf-8")

    def test_resolve_metadata_failures_preserve_stderr_diagnostics(self):
        rustc_ok = subprocess.CompletedProcess(["rustc"], 0, "host: test-host\n", "")
        failed = subprocess.CompletedProcess(
            ["cargo"], 101, "", "error: no matching package named mlua found\nwarning: progress\n")
        with mock.patch.object(lc.subprocess, "run", side_effect=[rustc_ok, failed]):
            with self.assertRaisesRegex(lc.ConformanceError,
                                        "locked offline Cargo metadata unavailable: "
                                        "error: no matching package named mlua found"):
                lc.resolve_metadata(Path("root"))
        broken = subprocess.CompletedProcess(
            ["cargo"], 0, '{"partial":', "warning: cargo stderr stayed separate\n")
        with mock.patch.object(lc.subprocess, "run", side_effect=[rustc_ok, broken]):
            with self.assertRaisesRegex(lc.ConformanceError,
                                        "is not JSON: .*; stderr: warning: cargo stderr stayed separate"):
                lc.resolve_metadata(Path("root"))
        rustc_failed = subprocess.CompletedProcess(["rustc"], 1, "", "error: rustc failed\n")
        with mock.patch.object(lc.subprocess, "run", side_effect=[rustc_failed]):
            with self.assertRaisesRegex(lc.ConformanceError, "rustc host unavailable: error: rustc failed"):
                lc.resolve_metadata(Path("root"))


if __name__ == "__main__":
    unittest.main()
