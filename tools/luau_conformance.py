"""Verify the pinned Luau 0.748 conformance corpus, linked inventory and reference build.

No VM or Luau parser lives here. Source admission and execution run through the
Rust tests and real AX applications; this script checks immutable inputs,
resolved dependencies, classifications, source differences and the upstream
CMake reference target. Ordinary checks never need the ignored archive cache.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
CLASSES = (
    "unmodified_guest_compatible",
    "shared_semantic_fragment",
    "upstream_only",
    "expected_ax_rejection",
)
PREPARED = ("draw", "export_refused", "init_guest_error", "not_run")
PACKAGES = ("libm", "luau0-src", "mlua", "mlua-sys")
HARNESS_ONLY = ("collectgarbage", "loadstring", "getfenv", "setfenv", "print")
FIXTURE = "tests/fixtures/conformance/arithmetic_closure.luau"
FRAGMENT_ID = "arithmetic_closure"
HEX64 = re.compile(r"^[0-9a-f]{64}$")
COMPILER_KEYS = ("optimization_level", "debug_level", "type_info_level", "coverage_level")
COMPILER = {
    "Game_and_probe": {"optimization_level": 0, "debug_level": 1, "type_info_level": 0, "coverage_level": 0},
    "Editor_and_document": {"optimization_level": 1, "debug_level": 1, "type_info_level": 0, "coverage_level": 0},
}


class ConformanceError(ValueError):
    pass


def check(condition, message):
    if not condition:
        raise ConformanceError(message)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def load_manifest(path):
    return json.loads(Path(path).read_bytes())


def manifest_path():
    return ROOT / "tests" / "luau_conformance.json"


def unique(pattern, text, cast, label):
    hits = re.findall(pattern, text)
    check(len(hits) == 1, f"{label}: expected one match, found {len(hits)}")
    return cast(hits[0])


def validate_expected(expected, where):
    check(isinstance(expected, dict) and expected, f"{where}: empty expected transcript")
    check("guard" in expected, f"{where}: missing guard root")
    for path, row in expected.items():
        check(path == "guard" or path.startswith("guard."), f"{where}: path outside guard: {path}")
        check(isinstance(row, dict), f"{where}: row is not an object: {path}")
        kind = row.get("kind")
        if kind == "table":
            check(isinstance(row.get("readonly"), bool), f"{where}: table row lacks readonly: {path}")
        elif kind == "boolean":
            check(isinstance(row.get("value"), bool), f"{where}: boolean row lacks value: {path}")
        elif kind == "number":
            check(isinstance(row.get("value"), str), f"{where}: number row lacks value: {path}")
        elif kind == "string":
            check(isinstance(row.get("bytes"), list) and all(isinstance(b, int) and 0 <= b <= 255 for b in row["bytes"]),
                  f"{where}: string row lacks bytes: {path}")
        else:
            raise ConformanceError(f"{where}: unsupported kind {kind!r} at {path}")
    check(expected["guard"]["kind"] == "table", f"{where}: guard is not a table")
    for path, row in expected.items():
        if row["kind"] == "string":
            text = bytes(row["bytes"]).decode("utf-8", "replace")
            check(not any(token in text for token in ("stack traceback", "attempt to ")),
                  f"{where}: host diagnostic stored at {path}")


def validate_linked(linked, root=ROOT):
    expected_keys = {
        "cxx_standard", "vector_width", "codegen", "longjmp", "max_cstack",
        "assertions", "compiler", "raw_baseline_host_setup", "game_host_setup",
    }
    check(isinstance(linked, dict) and set(linked) == expected_keys,
          f"linked configuration fields: {sorted(set(linked) ^ expected_keys)}")
    root = Path(root)
    filters = json.loads((root / "docs/luau-filter.json").read_bytes()).get("packages", {})
    check(set(filters) == set(PACKAGES)
          and all(isinstance(filters[name].get("features"), list) for name in PACKAGES),
          "docs/luau-filter.json resolved inventory changed")
    features = set(filters["mlua"]["features"]) | set(filters["mlua-sys"]["features"])
    check(not ({"luau-vector4", "luau-jit", "luau-codegen"} & features),
          "resolved metadata enables unsupported mlua features")
    check(linked["vector_width"] == 3, "linked vector_width contradicts docs/luau-filter.json")
    check(linked["codegen"] is False, "linked codegen must remain disabled")
    check(linked["longjmp"] is False, "linked longjmp must remain disabled")
    check(linked["max_cstack"] == 1000000, "linked max_cstack changed")
    build_rs = (root / "build.rs").read_text(encoding="utf-8")
    check(linked["cxx_standard"] == unique(r'\.std\("([^"]+)"\)', build_rs, str, "build.rs C++ standard"),
          "linked cxx_standard contradicts build.rs")
    check(linked["assertions"] == "debug_only", "linked assertions must be debug_only")
    compiler = linked["compiler"]
    check(isinstance(compiler, dict) and set(compiler) == set(COMPILER), "linked compiler variants")
    for name, values in compiler.items():
        check(isinstance(values, dict) and set(values) == set(COMPILER_KEYS), f"linked compiler fields: {name}")
        check(all(isinstance(v, int) and not isinstance(v, bool) for v in values.values()),
              f"linked compiler values: {name}")
    check(compiler == COMPILER, "linked compiler contradicts pinned compiler profile")
    check(isinstance(linked["raw_baseline_host_setup"], str) and "_G" in linked["raw_baseline_host_setup"]
          and "no collectgarbage/loadstring" in linked["raw_baseline_host_setup"],
          "linked raw baseline host setup must include _G and exclude harness globals")
    check(isinstance(linked["game_host_setup"], str) and linked["game_host_setup"],
          "linked Game host setup")


def validate_manifest(manifest, root=ROOT):
    check(manifest.get("schema") == 1, "unsupported manifest schema")
    upstream = manifest["upstream"]
    check(upstream["release"] == "0.748", "release mismatch")
    commit = upstream["commit"]
    check(re.fullmatch(r"[0-9a-f]{40}", commit), "invalid upstream commit")
    archive = upstream["archive"]
    check(HEX64.fullmatch(archive["sha256"]), "invalid archive checksum")
    check(archive["root"] == f"luau-{commit}", "archive root does not match commit")
    check(archive["files"] > 0, "archive file count")
    for license_file in upstream["licenses"]:
        check(HEX64.fullmatch(license_file["sha256"]), "invalid upstream license hash")
    crate = manifest["crate"]
    check(crate["name"] == "luau0-src" and crate["version"].startswith("0.24.1+luau748"), "crate pin")
    check(HEX64.fullmatch(crate["checksum"]), "invalid crate checksum")
    check(crate["package_vcs_sha1"] == "b1d1c809b3d6e0f27e37b9adf9bd46215677294f", "package provenance")
    check(crate["files"] == 245 and crate["matching_files"] == 243, "crate source counts")
    check(crate["extra_files"] == ["Custom/src/lextra.cpp", "Custom/src/lflags.cpp"], "crate-only files")

    reference = manifest["reference"]
    check(set(reference) == {
        "config", "target", "compile_options", "host_setup", "cmake_defaults",
        "configure_options", "cmake_minimum", "verified_hosts", "host_assertion_note",
        "early_return_tests",
    }, f"reference fields: {sorted(set(reference))}")
    check(reference["config"] == "Debug", "reference config must be Debug")
    check(reference["target"] == "Luau.Conformance", "reference target")
    options = reference["compile_options"]
    check(set(options) == {"optimization_level", "debug_level", "type_info_level",
                           "coverage_level", "vector_precision", "codegen"}, "reference compile options")
    check(all(isinstance(options[key], int) and not isinstance(options[key], bool) and 0 <= options[key] <= 2
              for key in ("optimization_level", "debug_level", "type_info_level", "coverage_level")),
          "reference compiler values")
    check(options["vector_precision"] in ("LUA_VECTOR_DOUBLE", "LUA_VECTOR_SINGLE"), "reference vector precision")
    check(isinstance(options["codegen"], bool), "reference codegen")
    check(reference["configure_options"] == {"LUAU_BUILD_CLI": "OFF", "LUAU_BUILD_TESTS": "ON"},
          "reference configure options")
    check(reference["cmake_minimum"] == "3.19", "reference CMake minimum")
    check(reference["early_return_tests"] == ["Native", "NativeTypeAnnotations"],
          "reference early-return tests")
    check(isinstance(reference["host_setup"], list) and reference["host_setup"]
          and all(isinstance(item, str) and item for item in reference["host_setup"]), "reference host setup")
    defaults = reference["cmake_defaults"]
    check(set(defaults) == {
        "LUAU_BUILD_CLI", "LUAU_BUILD_TESTS", "LUAU_VECTOR_FOUR_WIDE", "LUAU_VECTOR_DOUBLE",
        "LUAU_EXTERN_C", "LUAU_STATIC_CRT", "LUAU_BUILD_SHARED",
    }, "reference CMake default keys")
    check(defaults["LUAU_VECTOR_FOUR_WIDE"] == "OFF" and defaults["LUAU_VECTOR_DOUBLE"] == "OFF"
          and defaults["LUAU_EXTERN_C"] == "OFF", "reference CMake vector/longjmp defaults")
    hosts = reference["verified_hosts"]
    check(set(hosts) == {"windows-x86_64", "linux-x86_64"}, "reference host pins")
    for host, result in hosts.items():
        check(result["config"] == "Debug", f"{host}: reference runs Debug")
        check(result["test_cases"] > 0 and result["passed"] == result["test_cases"]
              and result["assertions"] > 0 and result["assertions_passed"] == result["assertions"]
              and result["skipped"] == 0 and result["status"] == "SUCCESS",
              f"{host}: invalid reference result")
    check(hosts["windows-x86_64"]["assertions"] == 12001
          and hosts["linux-x86_64"]["assertions"] == 11999,
          "exact reference host assertion totals changed")
    check("SharedCodeAllocator" in hosts["linux-x86_64"].get("note", ""), "Linux assertion-count note missing")

    validate_linked(manifest["linked"], root)

    corpus = manifest["corpus"]
    cases = corpus["cases"]
    ids = [c["id"] for c in cases]
    check(len(ids) == len(set(ids)), "duplicate corpus ID")
    check(ids == sorted(ids), "corpus IDs are not sorted")
    check(corpus["count"] == len(cases) and len(cases) > 0, "zero or mismatched corpus count")
    check(corpus["glob"] == "tests/conformance/*.luau", "corpus glob")
    counts = {name: 0 for name in CLASSES}
    prepared_counts = {name: 0 for name in PREPARED}
    by_id = {}
    for case in cases:
        check(case["id"].endswith(".luau") and "/" not in case["id"], f"invalid corpus ID: {case['id']}")
        check(HEX64.fullmatch(case["sha256"]), f"invalid source hash: {case['id']}")
        check(isinstance(case["bytes"], int) and case["bytes"] > 0, f"invalid bytes: {case['id']}")
        check(isinstance(case["lines"], int) and case["lines"] > 0, f"invalid lines: {case['id']}")
        check(case["class"] in CLASSES, f"unknown class: {case['id']}")
        check(isinstance(case["reason"], str) and len(case["reason"].strip()) >= 8, f"missing reason: {case['id']}")
        check(isinstance(case["upstream_test"], str) and case["upstream_test"], f"missing upstream test: {case['id']}")
        check(isinstance(case["upstream_setup"], list), f"invalid upstream setup: {case['id']}")
        prepared = case["prepared"]
        check(prepared in PREPARED, f"unknown prepared outcome: {case['id']}")
        if case["class"] == "unmodified_guest_compatible":
            check(prepared == "draw", f"{case['id']}: class requires prepared draw")
        elif case["class"] == "expected_ax_rejection":
            check(prepared in ("export_refused", "init_guest_error"),
                  f"{case['id']}: rejection class needs refusal or init failure")
        else:
            check(prepared == "not_run", f"{case['id']}: class must not run whole-script prepared check")
        counts[case["class"]] += 1
        prepared_counts[prepared] += 1
        by_id[case["id"]] = case
    check(corpus["summary"] == counts, f"summary does not match cases: {corpus['summary']} vs {counts}")
    check(corpus["prepared_summary"] == prepared_counts,
          f"prepared summary does not match cases: {corpus['prepared_summary']} vs {prepared_counts}")
    check(prepared_counts == {"draw": 2, "export_refused": 10, "init_guest_error": 4, "not_run": 41},
          f"prepared execution totals changed: {prepared_counts}")

    fragments = manifest["shared_fragments"]
    check(isinstance(fragments, list) and len(fragments) == 1,
          "expected exactly one shared fragment fixture")
    shared_ids = {c["id"] for c in cases if c["class"] == "shared_semantic_fragment"}
    sliced_ids = []
    for fragment in fragments:
        check(fragment["id"] == FRAGMENT_ID, "shared fragment id")
        check(fragment["fixture"] == FIXTURE, "shared fragment path")
        check(HEX64.fullmatch(fragment["fixture_sha256"]), f"invalid fixture hash: {fragment['id']}")
        check(fragment["harness_only_exclusions"] == list(HARNESS_ONLY), f"harness-only exclusions changed: {fragment['id']}")
        validate_expected(fragment["expected"], fragment["id"])
        slices = fragment["upstream_slices"]
        check(isinstance(slices, list) and len(slices) == 2, "both upstream slices required")
        for item in slices:
            check(item["case"] in by_id, f"slice references unknown case: {item['case']}")
            check(by_id[item["case"]]["class"] == "shared_semantic_fragment",
                  f"slice case is not shared_semantic_fragment: {item['case']}")
            check(isinstance(item["start_line"], int) and item["start_line"] >= 1, "slice start")
            check(isinstance(item["end_line"], int) and item["end_line"] >= item["start_line"], "slice end")
            check(HEX64.fullmatch(item["sha256"]), "slice hash")
            sliced_ids.append(item["case"])
    check(len(set(sliced_ids)) == len(sliced_ids) and set(sliced_ids) == shared_ids,
          f"shared cases must have exactly one slice: {sorted(shared_ids)} vs {sorted(sliced_ids)}")
    return by_id, counts


def verify_fixture(manifest, root=ROOT):
    root = Path(root)
    for fragment in manifest["shared_fragments"]:
        path = root / fragment["fixture"]
        check(path.is_file(), f"missing shared fixture: {fragment['fixture']}")
        data = path.read_bytes()
        check(sha256(data) == fragment["fixture_sha256"], f"immutable shared fixture changed: {fragment['fixture']}")
        text = data.decode("utf-8")
        for excluded in fragment["harness_only_exclusions"]:
            check(re.search(rf"\b{re.escape(excluded)}\b", text) is None,
                  f"shared fixture uses harness-only {excluded}")
        hashes = [item["sha256"] for item in fragment["upstream_slices"]]
        check(len(hashes) == 2 and len(set(hashes)) == 2, "slice hashes")


def verify_notices(manifest, root=ROOT):
    root = Path(root)
    upstream = {item["path"]: item for item in manifest["upstream"]["licenses"]}
    tracked = {
        upstream["LICENSE.txt"]["tracked"]: upstream["LICENSE.txt"]["sha256"],
        manifest["crate"]["license"]["tracked"]: manifest["crate"]["license"]["sha256"],
    }
    for name, digest in tracked.items():
        path = root / name
        check(path.is_file(), f"missing license notice: {name}")
        check(sha256(path.read_bytes()) == digest, f"license notice changed: {name}")


def discover_corpus(files):
    corpus = {}
    for name, data in files.items():
        match = re.fullmatch(r"tests/conformance/([^/]+\.luau)", name)
        if match:
            corpus[match.group(1)] = data
    return corpus


def test_blocks(source):
    matches = list(re.finditer(r'TEST_CASE\("([^"]+)"\)', source))
    blocks = {}
    for index, match in enumerate(matches):
        end = matches[index + 1].start() if index + 1 < len(matches) else len(source)
        blocks[match.group(1)] = source[match.start():end]
    return blocks


def verify_corpus(manifest, files, root=ROOT, fixture_text=None):
    root = Path(root)
    prefix = manifest["upstream"]["archive"]["root"] + "/"
    relative = {name[len(prefix):]: data for name, data in files.items() if name.startswith(prefix)}
    corpus = discover_corpus(relative)
    expected = manifest["corpus"]["cases"]
    expected_ids = {c["id"] for c in expected}
    found_ids = set(corpus)
    check(expected_ids and found_ids, "zero conformance scripts discovered or classified")
    new = sorted(found_ids - expected_ids)
    missing = sorted(expected_ids - found_ids)
    check(not new, f"untriaged new conformance scripts: {new}")
    check(not missing, f"missing conformance scripts: {missing}")
    conformance_source = relative.get("tests/Conformance.test.cpp", b"").decode("utf-8", "replace")
    blocks = test_blocks(conformance_source)
    by_id = {c["id"]: c for c in expected}
    checked = 0
    for case_id in sorted(found_ids):
        case = by_id[case_id]
        data = corpus[case_id]
        check(sha256(data) == case["sha256"], f"conformance script changed unexpectedly: {case_id}")
        check(len(data) == case["bytes"], f"conformance script byte count changed: {case_id}")
        check(len(data.splitlines()) == case["lines"], f"conformance script line count changed: {case_id}")
        test = case["upstream_test"]
        check(test in blocks, f"upstream test case missing for {case_id}: {test}")
        check(f'"{case_id}"' in blocks[test], f"upstream test {test} does not bind {case_id}")
        checked += 1
    check(checked == len(expected), "case count not fully checked")
    for fragment in manifest["shared_fragments"]:
        fixture = (root / fragment["fixture"]).read_bytes() if fixture_text is None else fixture_text
        for item in fragment["upstream_slices"]:
            lines = corpus[item["case"]].splitlines(keepends=True)
            check(item["end_line"] <= len(lines), f"slice past end of {item['case']}")
            piece = b"".join(lines[item["start_line"] - 1:item["end_line"]])
            check(sha256(piece) == item["sha256"], f"upstream slice changed: {item['case']}:{item['start_line']}")
            check(piece in fixture, f"fixture does not contain upstream slice {item['case']}:{item['start_line']}")
    return checked


def verify_crate(manifest, crate_files, source_dir=None):
    crate = manifest["crate"]
    prefix = f"{crate['name']}-{crate['version']}/"
    relative = {}
    for name, data in crate_files.items():
        check(name.startswith(prefix), f"unexpected crate archive root: {name}")
        relative[name[len(prefix):]] = data
    vcs_path = ".cargo_vcs_info.json"
    check(vcs_path in relative, "crate provenance file missing")
    vcs = json.loads(relative[vcs_path])
    check(vcs.get("git", {}).get("sha1") == crate["package_vcs_sha1"], "crate package provenance mismatch")
    check(sha256(relative["LICENSE"]) == crate["license"]["sha256"], "crate license mismatch")
    builder = "src/lib.rs"
    check(builder in relative, "crate builder source missing")
    luau = {name[len("luau/"):]: data for name, data in relative.items() if name.startswith("luau/")}
    check(len(luau) == crate["files"], f"crate source count changed: {len(luau)}")
    extra = sorted(name for name in luau if name.startswith("Custom/"))
    check(extra == crate["extra_files"], f"crate-only files changed: {extra}")
    check(sum(1 for name in luau if not name.startswith("Custom/")) == crate["matching_files"],
          "crate common source count changed")
    if source_dir is not None:
        source_dir = Path(source_dir)
        check((source_dir / vcs_path).is_file(), "registry source provenance file missing")
        check(json.loads((source_dir / vcs_path).read_bytes()).get("git", {}).get("sha1") == crate["package_vcs_sha1"],
              "registry source provenance mismatch")
        src = source_dir / "luau"
        found = {p.relative_to(src).as_posix(): p.read_bytes() for p in src.rglob("*") if p.is_file()}
        check(found == luau, "registry source tree differs from the verified crate archive")
        check((source_dir / builder).is_file(), "registry builder source missing")
        check((source_dir / builder).read_bytes() == relative[builder],
              "registry builder source differs from the verified crate archive")
    return luau


def verify_upstream_sources(manifest, files, luau):
    archive = manifest["upstream"]["archive"]
    root = archive["root"] + "/"
    relative = {}
    for name, data in files.items():
        check(name.startswith(root), f"unexpected upstream archive root: {name}")
        relative[name[len(root):]] = data
    check(len(relative) == archive["files"], f"upstream archive file count changed: {len(relative)}")
    for item in manifest["upstream"]["licenses"]:
        check(sha256(relative[item["path"]]) == item["sha256"], f"upstream license changed: {item['path']}")
    components = manifest["upstream"]["components"]
    upstream_sources = {}
    for name, data in relative.items():
        top = name.split("/", 1)[0]
        if top in components:
            upstream_sources[name] = data
    check(len(upstream_sources) == manifest["upstream"]["component_files"],
          f"upstream component file count changed: {len(upstream_sources)}")
    identical, differing, extra, absent = [], [], [], []
    for name, data in sorted(luau.items()):
        if name.startswith("Custom/"):
            extra.append(name)
            continue
        if name not in upstream_sources:
            absent.append(name)
        elif upstream_sources[name] == data:
            identical.append(name)
        else:
            differing.append(name)
    missing = sorted(set(upstream_sources) - set(luau))
    check(not differing, f"crate sources differ from upstream: {differing}")
    check(not absent, f"crate common sources missing upstream paths: {absent}")
    check(not missing, f"upstream component files missing from crate: {missing}")
    check(len(identical) == manifest["crate"]["matching_files"], f"identical source count changed: {len(identical)}")
    check(sorted(extra) == manifest["crate"]["extra_files"], f"extra files changed: {sorted(extra)}")
    return {"identical": len(identical), "extra": extra, "upstream": len(upstream_sources)}


def verify_reference_config(manifest, files):
    prefix = manifest["upstream"]["archive"]["root"] + "/"
    relative = {name[len(prefix):]: data for name, data in files.items() if name.startswith(prefix)}
    cmake = relative["CMakeLists.txt"].decode("utf-8", "replace")
    reference = manifest["reference"]
    for key, value in reference["cmake_defaults"].items():
        pattern = rf'option\({re.escape(key)}\s+"[^"]*"\s+{re.escape(value)}\)'
        check(re.search(pattern, cmake) is not None, f"reference option differs in CMakeLists.txt: {key}")
    conformance = relative["tests/Conformance.test.cpp"].decode("utf-8", "replace")
    match = re.search(r"static lua_CompileOptions defaultOptions\(\)\s*\{(?P<body>.*?)\n\}", conformance, re.S)
    check(match is not None, "Conformance defaultOptions missing")
    body = match.group("body")
    check("copts.optimizationLevel = optimizationLevel;" in body
          and "copts.vectorPrecision = LUA_VECTOR_DOUBLE;" in body and "coverageLevel" not in body,
          "Conformance defaultOptions differs")
    debug = unique(r"copts\.debugLevel = (\d+);", body, int, "Conformance debug level")
    type_info = unique(r"copts\.typeInfoLevel = (\d+);", body, int, "Conformance type info level")
    main_cpp = relative["tests/main.cpp"].decode("utf-8", "replace")
    optimization = unique(r"int optimizationLevel = (\d+);", main_cpp, int, "reference optimization")
    codegen = unique(r"bool codegen = (true|false);", main_cpp, lambda value: value == "true", "reference codegen")
    derived = {
        "optimization_level": optimization,
        "debug_level": debug,
        "type_info_level": type_info,
        "coverage_level": 0,
        "vector_precision": "LUA_VECTOR_DOUBLE",
        "codegen": codegen,
    }
    check(reference["compile_options"] == derived,
          f"reference compile options contradict upstream source: {reference['compile_options']} vs {derived}")
    blocks = test_blocks(conformance)
    for name in reference["early_return_tests"]:
        check(name in blocks, f"early-return test missing: {name}")
        check(re.search(r"if \(!codegen \|\| !luau_codegen_supported\(\)\)\s*return;", blocks[name]) is not None,
              f"early-return test changed: {name}")
    for snippet in ("collectgarbage", "loadstring", "luaL_sandbox(L)", "luaL_sandboxthread(L)",
                    '"limitedstack"', 'setfield(L, -1, "_G")'):
        check(snippet in conformance, f"reference harness setup missing: {snippet}")


def compact_rust(text):
    return re.sub(r"\s+", "", text)


def check_compiler_configuration(mod_source, compile_source, baseline_source, host_source):
    constructors = list(re.finditer(
        r"fn\s+compiler\s*\(\s*\)\s*->\s*mlua\s*::\s*chunk\s*::\s*Compiler\s*\{(?P<body>[^{}]*)\}",
        mod_source))
    check(len(constructors) == 1, "Game compiler constructor missing or duplicated")
    check(compact_rust(constructors[0].group("body"))
          == "mlua::chunk::Compiler::new().set_optimization_level(0).set_debug_level(1)",
          "Game compiler constructor must be exactly "
          "Compiler::new().set_optimization_level(0).set_debug_level(1)")
    chunks = re.search(r"\bfn\s+chunks\s*\(", compile_source)
    check(chunks is not None, "Game compile chunks function missing")
    end = compile_source.find("\n}", chunks.end())
    check(end != -1, "Game compile chunks function end missing")
    body = re.sub(r"//[^\n]*", "", compile_source[chunks.start():end + 2])
    tight = compact_rust(body)
    # Check who compiles each chunk without coupling the profile to diagnostics.
    # The Rust test compares the bytes that actually leave this function.
    uses = (
        "let compiler = compiler();",
        "probe(source, &compiler);",
        "let wrapper = compiler.compile(wrapper).map_err(",
        "let guest = compiler.compile(adjusted.as_bytes()).map_err(",
    )
    for use in uses:
        _, found, tight = tight.partition(compact_rust(use))
        check(found, f"Game compile chunks expected compiler use: {use}")
    check(len(re.findall(r"\bcompiler\b", body)) == len(re.findall(r"\bcompiler\b", " ".join(uses))),
          "Game compile chunks has extra or missing compiler uses")
    check(len(re.findall(r"mlua\s*::\s*chunk\s*::\s*Compiler", body)) == 1,
          "Game compile chunks substitutes a compiler")
    baseline_source = compact_rust(baseline_source)
    check(baseline_source.count("letcode=compiler().compile(source).unwrap();") == 1
          and len(re.findall(r"(?<![A-Za-z0-9_])compiler\(\)", baseline_source)) == 1,
          "raw baseline caller must be exactly compiler().compile(source).unwrap()")
    check("Compiler" not in host_source and "set_compiler" not in host_source,
          "unexpected Editor compiler override")
    host_source = compact_rust(host_source)
    for call in (
        "lua.load(source).set_mode(ChunkMode::Text).set_environment(env).eval()",
        'lua.load(source).set_name("trusted-editor").set_mode(ChunkMode::Text)'
        ".set_environment(env).eval::<Function>()",
    ):
        check(host_source.count(call) == 1, "Editor compiler setup changed")


def verify_linked_config(manifest, crate_files, chain, root=ROOT):
    crate = manifest["crate"]
    prefix = f"{crate['name']}-{crate['version']}/"
    crate_lib = crate_files[prefix + "src/lib.rs"].decode("utf-8", "replace")
    for snippet in ("max_cstack_size: 1000000", "use_longjmp: false", "enable_codegen: false",
                    "vector_size: 3", '.std("c++17")', '.define("LUAI_MAXCSTACK"',
                    '.define("LUA_VECTOR_SIZE"', '.define("LUA_API", "extern \\"C\\"")',
                    'if cfg!(debug_assertions)', 'config.define("LUAU_ENABLE_ASSERT", None)',
                    '"-fno-math-errno"'):
        check(snippet in crate_lib, f"linked crate source missing: {snippet}")
    mlua_sys = chain["mlua-sys"]["path"]
    vendored = (mlua_sys / "build/find_vendored.rs").read_text(encoding="utf-8")
    check("set_max_cstack_size(1000000)" in vendored
          and ".enable_codegen(cfg!(feature = \"luau-codegen\"))" in vendored,
          "mlua-sys build mapping differs")
    vector = re.search(r"set_vector_size\(if cfg!\(feature = \"luau-vector4\"\) \{ (\d+) \} else \{ (\d+) \}\)",
                       vendored)
    check(vector is not None, "mlua-sys vector ABI mapping missing")
    features = set(chain["mlua-sys"]["features"])
    actual = {
        "cxx_standard": unique(r'\.std\("([^"]+)"\)', crate_lib, str, "crate C++ standard"),
        "vector_width": int(vector.group(1)) if "luau-vector4" in features else int(vector.group(2)),
        "codegen": "luau-codegen" in features,
        "longjmp": unique(r"use_longjmp: (true|false)", crate_lib, lambda value: value == "true", "crate longjmp"),
        "max_cstack": unique(r"set_max_cstack_size\((\d+)\)", vendored, int, "mlua-sys max cstack"),
    }
    check(actual["vector_width"] == unique(r"vector_size: (\d+)", crate_lib, int, "crate vector size")
          or actual["vector_width"] == 4, "crate vector ABI mismatch")
    check(actual["max_cstack"] == unique(r"max_cstack_size: (\d+)", crate_lib, int, "crate max cstack"),
          "crate max cstack mismatch")
    mlua = chain["mlua"]["path"]
    chunk = (mlua / "src/chunk.rs").read_text(encoding="utf-8")
    default_block = re.search(r"impl Default for Compiler.*?pub const fn new\(\) -> Self \{(?P<body>.*?)\n    \}",
                              chunk, re.S)
    check(default_block is not None, "mlua Compiler default missing")
    body = default_block.group("body")
    defaults = {
        "optimization_level": unique(r"optimization_level: (\d+)", body, int, "mlua optimization"),
        "debug_level": unique(r"debug_level: (\d+)", body, int, "mlua debug"),
        "type_info_level": unique(r"type_info_level: (\d+)", body, int, "mlua type info"),
        "coverage_level": unique(r"coverage_level: (\d+)", body, int, "mlua coverage"),
    }
    root = Path(root)
    check_compiler_configuration(
        (root / "src/game/mod.rs").read_text(encoding="utf-8"),
        (root / "src/game/compile.rs").read_text(encoding="utf-8"),
        (root / "src/game/baseline.rs").read_text(encoding="utf-8"),
        (root / "src/host.rs").read_text(encoding="utf-8"),
    )
    actual["compiler"] = {
        "Game_and_probe": {**defaults, "optimization_level": 0, "debug_level": 1},
        "Editor_and_document": dict(defaults),
    }
    actual["assertions"] = "debug_only"
    linked = manifest["linked"]
    for key in ("cxx_standard", "vector_width", "codegen", "longjmp", "max_cstack", "assertions", "compiler"):
        check(linked[key] == actual[key],
              f"declared linked {key} differs from actual chain: {linked[key]!r} vs {actual[key]!r}")


def read_tar_bytes(data):
    files = {}
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            if not member.isfile():
                continue
            check(not member.name.startswith("/") and ".." not in member.name.split("/"),
                  f"unsafe archive member: {member.name}")
            check(member.name not in files, f"duplicate archive member: {member.name}")
            files[member.name] = archive.extractfile(member).read()
    return files


def open_archive(archive_path, manifest):
    archive_path = Path(archive_path)
    check(archive_path.is_file(), f"missing archive: {archive_path}")
    data = archive_path.read_bytes()
    check(sha256(data) == manifest["upstream"]["archive"]["sha256"], f"archive checksum changed: {archive_path}")
    return data


def resolve_metadata(root=ROOT):
    rustc = subprocess.run(["rustc", "-vV"], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                           encoding="utf-8")
    if rustc.returncode != 0:
        detail = rustc.stderr or rustc.stdout or ""
        raise ConformanceError(f"rustc host unavailable: {detail[-2000:]}")
    host = next((line[len("host: "):] for line in rustc.stdout.splitlines() if line.startswith("host: ")), None)
    check(host is not None, "rustc host missing")
    cargo = os.environ.get("CARGO", "cargo")
    result = subprocess.run([cargo, "metadata", "--locked", "--offline", "--format-version", "1",
                             "--filter-platform", host], cwd=root, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, encoding="utf-8")
    if result.returncode != 0:
        detail = result.stderr or result.stdout or ""
        raise ConformanceError(f"locked offline Cargo metadata unavailable: {detail[-2000:]}")
    try:
        metadata = json.loads(result.stdout)
    except json.JSONDecodeError as error:
        detail = (result.stderr or "").strip()
        suffix = f"; stderr: {detail[-2000:]}" if detail else ""
        raise ConformanceError(f"locked offline Cargo metadata is not JSON: {error}{suffix}") from error
    return host, metadata


def verify_metadata_chain(manifest, metadata, lock, filter_data):
    check(filter_data.get("schema") == 1 and set(filter_data.get("packages", {})) == set(PACKAGES),
          "docs/luau-filter.json resolved inventory changed")
    metadata_packages = metadata["packages"]
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    chain = {}
    for name in PACKAGES:
        packages = [p for p in metadata_packages if p["name"] == name]
        check(len(packages) == 1, f"resolved package missing or duplicated: {name}")
        package = packages[0]
        node = nodes.get(package["id"])
        check(node is not None, f"resolve node missing: {name}")
        entries = [p for p in lock["package"] if p["name"] == name and p["version"] == package["version"]]
        check(len(entries) == 1 and entries[0].get("checksum"), f"lock entry missing: {name}")
        actual = {
            "version": package["version"],
            "checksum": entries[0]["checksum"],
            "features": sorted(node["features"]),
        }
        expected = filter_data["packages"][name]
        check(actual["version"] == expected["version"] and actual["checksum"] == expected["checksum"]
              and actual["features"] == sorted(expected["features"]),
              f"resolved {name} differs from docs/luau-filter.json: {actual} vs {expected}")
        path = Path(package["manifest_path"]).parent
        check(path.is_dir(), f"resolved package path missing: {name}")
        chain[name] = {**actual, "path": path}
    check(chain["luau0-src"]["version"] == manifest["crate"]["version"]
          and chain["luau0-src"]["checksum"] == manifest["crate"]["checksum"],
          "resolved luau0-src differs from manifest crate pin")
    return chain


def crate_archive_bytes(manifest, source_dir):
    crate = manifest["crate"]
    package = f"{crate['name']}-{crate['version']}"
    source_dir = Path(source_dir)
    candidate = source_dir.parent.parent.parent / "cache" / source_dir.parent.name / f"{source_dir.name}.crate"
    check(candidate.is_file(), f"cached crate archive missing beside metadata source: {candidate}")
    data = candidate.read_bytes()
    check(sha256(data) == crate["checksum"], f"crate archive checksum changed: {candidate}")
    return data


def verify(archive_path, root=ROOT, manifest_file=None):
    root = Path(root)
    manifest = load_manifest(manifest_file or manifest_path())
    by_id, counts = validate_manifest(manifest, root)
    verify_fixture(manifest, root)
    verify_notices(manifest, root)
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    filter_data = json.loads((root / "docs" / "luau-filter.json").read_text(encoding="utf-8"))
    host, metadata = resolve_metadata(root)
    chain = verify_metadata_chain(manifest, metadata, lock, filter_data)
    crate_files = read_tar_bytes(crate_archive_bytes(manifest, chain["luau0-src"]["path"]))
    luau = verify_crate(manifest, crate_files, chain["luau0-src"]["path"])
    archive_bytes = open_archive(archive_path, manifest)
    files = read_tar_bytes(archive_bytes)
    diffs = verify_upstream_sources(manifest, files, luau)
    verify_reference_config(manifest, files)
    verify_linked_config(manifest, crate_files, chain, root)
    checked = verify_corpus(manifest, files, root)
    skipped = [c for c in manifest["corpus"]["cases"] if c["class"] in ("upstream_only", "expected_ax_rejection")]
    return {
        "host": host,
        "cases": checked,
        "counts": counts,
        "source": diffs,
        "skipped": skipped,
        "fragments": [f["id"] for f in manifest["shared_fragments"]],
    }


def parse_reference_output(text, status=0):
    check(status == 0, f"reference conformance exited {status}")
    cases = re.search(r"test cases:\s+(\d+)\s+\|\s+(\d+) passed\s+\|\s+(\d+) failed\s+\|\s+(\d+) skipped", text)
    assertions = re.search(r"assertions:\s+(\d+)\s+\|\s+(\d+) passed\s+\|\s+(\d+) failed", text)
    check(cases is not None, "reference test-case summary missing")
    check(assertions is not None, "reference assertion summary missing")
    total, passed, failed, skipped = map(int, cases.groups())
    atotal, apassed, afailed = map(int, assertions.groups())
    check(total > 0 and atotal > 0, "reference ran zero tests or assertions")
    check(failed == 0 and afailed == 0 and passed == total and apassed == atotal,
          f"reference failures: cases {passed}/{total}, assertions {apassed}/{atotal}")
    check(skipped == 0, f"reference skipped {skipped} cases")
    return {"test_cases": total, "passed": passed, "assertions": atotal, "assertions_passed": apassed,
            "skipped": skipped, "status": "SUCCESS"}


def reference_host():
    system = platform.system().lower()
    machine = platform.machine().lower()
    if machine in ("amd64", "x86_64"):
        machine = "x86_64"
    return f"{system}-{machine}"


def reference_expected(manifest, host=None, config="Debug"):
    host = host or reference_host()
    check(config == manifest["reference"]["config"],
          f"reference config must be {manifest['reference']['config']} on every host")
    pinned = manifest["reference"]["verified_hosts"].get(host)
    check(pinned is not None,
          f"no pinned reference totals for {host}; measure Debug and record exact host totals in review")
    return pinned


def cmake_version():
    result = subprocess.run(["cmake", "--version"], check=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    match = re.search(r"cmake version (\d+)\.(\d+)(?:\.(\d+))?", result.stdout)
    check(match is not None, "cannot parse CMake version")
    return tuple(int(part or 0) for part in match.groups())


def extract_verified(archive_bytes, manifest, destination):
    dest = Path(destination)
    dest.mkdir(parents=True, exist_ok=False)
    check(hasattr(tarfile, "data_filter"), "Python tarfile data filter is required")
    try:
        with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode="r:gz") as archive:
            archive.extractall(dest, filter="data")
    except tarfile.TarError as error:
        raise ConformanceError(f"unsafe upstream archive: {error}") from error
    source = dest / manifest["upstream"]["archive"]["root"]
    check(source.is_dir(), "extracted upstream source missing")
    return source


def run_checked(args, what, env=None, cwd=None):
    result = subprocess.run(args, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if result.returncode != 0:
        tail = "\n".join(result.stdout.splitlines()[-30:])
        raise ConformanceError(f"{what} failed ({result.returncode}): {tail}")
    return result.stdout


def reference(archive_path, manifest_file=None, jobs=None):
    manifest = load_manifest(manifest_file or manifest_path())
    validate_manifest(manifest)
    verify_fixture(manifest)
    verify_notices(manifest)
    archive_bytes = open_archive(archive_path, manifest)
    config = manifest["reference"]["config"]
    minimum = tuple(int(part) for part in manifest["reference"]["cmake_minimum"].split("."))
    check(cmake_version() >= minimum, f"reference build needs CMake >= {manifest['reference']['cmake_minimum']}")
    pinned = reference_expected(manifest, config=config)
    with tempfile.TemporaryDirectory(prefix="ax-luau-reference-") as tmp:
        root = Path(tmp)
        source_dir = extract_verified(archive_bytes, manifest, root / "source")
        build_dir = root / "build"
        configure = ["cmake", "-S", str(source_dir), "-B", str(build_dir),
                     f"-DCMAKE_BUILD_TYPE={config}"]
        for key, value in sorted(manifest["reference"]["configure_options"].items()):
            configure.append(f"-D{key}={value}")
        run_checked(configure, "reference configure")
        build = ["cmake", "--build", str(build_dir), "--target", "Luau.Conformance", "--config", config]
        if jobs:
            build += ["--parallel", str(jobs)]
        run_checked(build, "reference build")
        candidates = [build_dir / config / "Luau.Conformance.exe", build_dir / config / "Luau.Conformance",
                      build_dir / "Luau.Conformance.exe", build_dir / "Luau.Conformance"]
        executable = next((p for p in candidates if p.is_file()), None)
        check(executable is not None, "Luau.Conformance executable not found")
        env = dict(os.environ)
        env["LUAU_CONFORMANCE_SOURCE_DIR"] = str(source_dir / "tests" / "conformance")
        result = subprocess.run([str(executable)], cwd=source_dir, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        observed = parse_reference_output(result.stdout, result.returncode)
        check(observed["test_cases"] == pinned["test_cases"]
              and observed["passed"] == pinned["passed"]
              and observed["assertions"] == pinned["assertions"]
              and observed["assertions_passed"] == pinned["assertions_passed"]
              and observed["skipped"] == pinned["skipped"],
              f"reference counts changed on {reference_host()}: {observed} vs pinned {pinned}")
        return {"host": reference_host(), "verified": observed}


def script_source(body, positive):
    call = 'assert(test() == "OK")' if positive else "test()"
    return (
        "local function test()\n"
        + body
        + "\nend\nreturn {\n"
        + "  init = function()\n    " + call + "\n  end,\n"
        + "  update = function() ax.finish_match({ draw = true }) end,\n"
        + "  draw = function() end,\n}\n"
    )


def classify_script_outcome(export_code, export_stderr=b"", rom_exists=False, run_code=None, report=None):
    if export_code != 0:
        refused = (export_code == 1 and not rom_exists
                   and re.search(rb"main\.luau:\d+", export_stderr) is not None)
        return "export_refused" if refused else "unexpected"
    if not rom_exists:
        return "unexpected"
    if run_code == 0 and isinstance(report, dict):
        result = report.get("result")
        if isinstance(result, dict) and result.get("outcome", {}).get("kind") == "draw":
            return "draw"
    if (run_code == 4 and isinstance(report, dict) and report.get("phase") == "init"
            and report.get("reason") == "guest_error" and report.get("initialized") is False):
        return "init_guest_error"
    return "unexpected"


def scripts(archive_path, devkit=None, console=None, manifest_file=None, root=ROOT):
    from pickup_support import SESSION, release_pair
    root = Path(root)
    manifest = load_manifest(manifest_file or manifest_path())
    validate_manifest(manifest, root)
    verify_fixture(manifest, root)
    verify_notices(manifest, root)
    archive_bytes = open_archive(archive_path, manifest)
    files = read_tar_bytes(archive_bytes)
    verify_corpus(manifest, files, root)
    if devkit is None or console is None:
        default_console, default_devkit = release_pair()
        devkit = devkit or default_devkit
        console = console or default_console
    devkit, console = Path(devkit).resolve(), Path(console).resolve()
    check(devkit.is_file() and console.is_file(), f"missing AX applications: {devkit}, {console}")
    prefix = manifest["upstream"]["archive"]["root"] + "/"
    corpus = discover_corpus({k[len(prefix):]: v for k, v in files.items() if k.startswith(prefix)})
    project = (root / "tests/support/pickup.toml").read_bytes()
    mesh = (root / "examples/pickup/mesh.json").read_bytes()
    session = json.dumps(SESSION, separators=(",", ":")).encode("utf-8")
    expected = {}
    for case in manifest["corpus"]["cases"]:
        if case["prepared"] != "not_run":
            expected[case["id"]] = (case["prepared"], corpus[case["id"]].decode("utf-8"))
    check(len(expected) == 16, f"prepared script coverage: {len(expected)}")
    observed = {}
    with tempfile.TemporaryDirectory(prefix="ax-luau-scripts-") as tmp:
        temp = Path(tmp)
        for case_id, (want, body) in sorted(expected.items()):
            work = temp / case_id.removesuffix(".luau")
            source, play = work / "source", work / "play"
            source.mkdir(parents=True)
            play.mkdir()
            (source / "ax.toml").write_bytes(project)
            (source / "mesh.json").write_bytes(mesh)
            (source / "main.luau").write_bytes(script_source(body, want == "draw").encode("utf-8"))
            cart = play / "game.axrom"
            export = subprocess.run([str(devkit), "export", str(source), str(cart)],
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=45)
            rom_exists = cart.is_file()
            if export.returncode != 0 or not rom_exists:
                outcome = classify_script_outcome(export.returncode, export.stderr, rom_exists)
                check(outcome != "unexpected",
                      f"prepared script {case_id}: DevKit export failed unexpectedly "
                      f"(exit {export.returncode}, rom={rom_exists}): "
                      f"{export.stderr[:400].decode('utf-8', 'replace')}")
            else:
                (play / "session.json").write_bytes(session)
                run = subprocess.run(
                    [str(console), "run", "game.axrom", "--session", "session.json", "--ticks", "1",
                     "--neutral", "--out", "out"], cwd=play, stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE, timeout=45)
                report_path = play / "out/report.json"
                report = json.loads(report_path.read_bytes()) if report_path.is_file() else None
                outcome = classify_script_outcome(0, export.stderr, True, run.returncode, report)
            observed[case_id] = outcome
            check(outcome == want, f"prepared script {case_id}: expected {want}, observed {outcome}")
    summary = {"not_run": len(manifest["corpus"]["cases"]) - len(expected)}
    for outcome in observed.values():
        summary[outcome] = summary.get(outcome, 0) + 1
    check(summary == manifest["corpus"]["prepared_summary"], f"prepared summary: {summary}")
    return {"prepared": observed, "summary": summary}


def report(result):
    counts = result["counts"]
    print(f"verified Luau 0.748 conformance inputs on {result['host']}:")
    print("  " + ", ".join(f"{name}={counts[name]}" for name in CLASSES))
    source = result["source"]
    print(f"  sources: {source['identical']} identical common files + {len(source['extra'])} Custom files")
    print("  shared fragments: " + ", ".join(result["fragments"]))
    for case in result["skipped"]:
        print(f"  {case['class']}: {case['id']}: {case['reason']}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    verify_parser = sub.add_parser("verify", help="verify pinned archive, resolved dependencies, corpus and manifest")
    verify_parser.add_argument("--archive", default=ROOT / "target" / "ax-upstream-339" / "luau-748.tar.gz")
    verify_parser.add_argument("--manifest", default=manifest_path())
    manifest_parser = sub.add_parser("manifest", help="validate tracked manifest and inputs only (no caches)")
    manifest_parser.add_argument("--manifest", default=manifest_path())
    scripts_parser = sub.add_parser("scripts", help="run prepared Game export/Console controls for admitted/rejected scripts")
    scripts_parser.add_argument("--archive", default=ROOT / "target" / "ax-upstream-339" / "luau-748.tar.gz")
    scripts_parser.add_argument("--manifest", default=manifest_path())
    scripts_parser.add_argument("--devkit")
    scripts_parser.add_argument("--console")
    ref = sub.add_parser("reference", help="build and run upstream Luau.Conformance separately")
    ref.add_argument("--archive", default=ROOT / "target" / "ax-upstream-339" / "luau-748.tar.gz")
    ref.add_argument("--manifest", default=manifest_path())
    ref.add_argument("--jobs", type=int)
    args = parser.parse_args(argv)
    try:
        if args.command == "verify":
            result = verify(args.archive, manifest_file=args.manifest)
            report(result)
        elif args.command == "manifest":
            manifest = load_manifest(args.manifest)
            _, counts = validate_manifest(manifest)
            verify_fixture(manifest)
            verify_notices(manifest)
            print("manifest ok: " + ", ".join(f"{name}={counts[name]}" for name in CLASSES))
        elif args.command == "scripts":
            result = scripts(args.archive, args.devkit, args.console, args.manifest)
            print(json.dumps(result, indent=2))
        else:
            result = reference(args.archive, args.manifest, args.jobs)
            print(json.dumps(result, indent=2))
    except (ConformanceError, OSError) as error:
        print(f"conformance: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
