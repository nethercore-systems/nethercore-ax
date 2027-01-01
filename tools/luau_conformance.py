"""Verify the pinned Luau 0.748 conformance corpus and reference build.

No VM or Luau parser lives here. Source admission and the shared raw/Game
execution comparison are Rust tests; this script checks immutable inputs,
provenance, classifications, source differences and the upstream CMake
reference target. Ordinary checks never need the ignored archive cache.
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
HARNESS_ONLY = ("collectgarbage", "loadstring", "getfenv", "setfenv", "print")
HEX64 = re.compile(r"^[0-9a-f]{64}$")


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


def validate_manifest(manifest):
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
    check(reference["target"] == "Luau.Conformance", "reference target")
    check(reference["configure_options"] == {"LUAU_BUILD_CLI": "OFF", "LUAU_BUILD_TESTS": "ON"},
          "reference configure options")
    check(reference["cmake_defaults"]["LUAU_VECTOR_FOUR_WIDE"] == "OFF"
          and reference["cmake_defaults"]["LUAU_VECTOR_DOUBLE"] == "OFF"
          and reference["cmake_defaults"]["LUAU_EXTERN_C"] == "OFF", "reference CMake defaults")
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
    corpus = manifest["corpus"]
    cases = corpus["cases"]
    ids = [c["id"] for c in cases]
    check(len(ids) == len(set(ids)), "duplicate corpus ID")
    check(ids == sorted(ids), "corpus IDs are not sorted")
    check(corpus["count"] == len(cases) and len(cases) > 0, "zero or mismatched corpus count")
    counts = {name: 0 for name in CLASSES}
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
        counts[case["class"]] += 1
        by_id[case["id"]] = case
    check(corpus["summary"] == counts, f"summary does not match cases: {corpus['summary']} vs {counts}")
    fragments = manifest["shared_fragments"]
    check(isinstance(fragments, list) and fragments, "missing shared fragment")
    shared_ids = {c["id"] for c in cases if c["class"] == "shared_semantic_fragment"}
    sliced_ids = set()
    for fragment in fragments:
        check(fragment["fixture"].startswith("tests/fixtures/"), f"fixture outside tests/fixtures: {fragment['id']}")
        check(HEX64.fullmatch(fragment["fixture_sha256"]), f"invalid fixture hash: {fragment['id']}")
        check(fragment["harness_only_exclusions"] == list(HARNESS_ONLY), f"harness-only exclusions changed: {fragment['id']}")
        validate_expected(fragment["expected"], fragment["id"])
        check(isinstance(fragment["upstream_slices"], list) and fragment["upstream_slices"], "missing upstream slices")
        for item in fragment["upstream_slices"]:
            check(item["case"] in by_id, f"slice references unknown case: {item['case']}")
            check(by_id[item["case"]]["class"] == "shared_semantic_fragment",
                  f"slice case is not shared_semantic_fragment: {item['case']}")
            check(isinstance(item["start_line"], int) and item["start_line"] >= 1, "slice start")
            check(isinstance(item["end_line"], int) and item["end_line"] >= item["start_line"], "slice end")
            check(HEX64.fullmatch(item["sha256"]), "slice hash")
            sliced_ids.add(item["case"])
    check(sliced_ids == shared_ids, f"shared cases without slices: {sorted(shared_ids - sliced_ids)}")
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
        check(hashes and len(set(hashes)) == len(hashes), "slice hashes")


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
    by_id = {c["id"]: c for c in expected}
    checked = 0
    for case_id in sorted(found_ids):
        case = by_id[case_id]
        data = corpus[case_id]
        check(sha256(data) == case["sha256"], f"conformance script changed unexpectedly: {case_id}")
        check(len(data) == case["bytes"], f"conformance script byte count changed: {case_id}")
        check(len(data.splitlines()) == case["lines"], f"conformance script line count changed: {case_id}")
        check(f'TEST_CASE("{case["upstream_test"]}")' in conformance_source,
              f"upstream test name missing for {case_id}: {case['upstream_test']}")
        check(f'"{case_id}"' in conformance_source, f"upstream harness does not name {case_id}")
        checked += 1
    check(checked == len(expected), "case count not fully checked")
    fixture_cache = {}
    for fragment in manifest["shared_fragments"]:
        fixture = fixture_cache.get(fragment["fixture"])
        if fixture is None:
            fixture = (root / fragment["fixture"]).read_bytes() if fixture_text is None else fixture_text
            fixture_cache[fragment["fixture"]] = fixture
        for item in fragment["upstream_slices"]:
            lines = corpus[item["case"]].splitlines(keepends=True)
            check(item["end_line"] <= len(lines), f"slice past end of {item['case']}")
            piece = b"".join(lines[item["start_line"] - 1:item["end_line"]])
            check(sha256(piece) == item["sha256"], f"upstream slice changed: {item['case']}:{item['start_line']}")
            check(piece in fixture, f"fixture does not contain upstream slice {item['case']}:{item['start_line']}")
    return checked


def verify_crate(manifest, crate_files, source_dir=None, root=ROOT):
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


def verify_build_config(manifest, files, crate_files, root=ROOT):
    prefix = manifest["upstream"]["archive"]["root"] + "/"
    relative = {name[len(prefix):]: data for name, data in files.items() if name.startswith(prefix)}
    cmake = relative["CMakeLists.txt"].decode("utf-8", "replace")
    for key, value in manifest["reference"]["cmake_defaults"].items():
        pattern = rf'option\({re.escape(key)}\s+"[^"]*"\s+{re.escape(value)}\)'
        check(re.search(pattern, cmake) is not None, f"reference option differs in CMakeLists.txt: {key}")
    conformance = relative["tests/Conformance.test.cpp"].decode("utf-8", "replace")
    for snippet in (
        "copts.optimizationLevel = optimizationLevel;",
        "copts.debugLevel = 1;",
        "copts.typeInfoLevel = 1;",
        "copts.vectorPrecision = LUA_VECTOR_DOUBLE;",
    ):
        check(snippet in conformance, f"reference compiler option missing: {snippet}")
    main_cpp = relative["tests/main.cpp"].decode("utf-8", "replace")
    check("int optimizationLevel = 1;" in main_cpp and "bool codegen = false;" in main_cpp,
          "reference defaults differ in tests/main.cpp")
    crate = manifest["crate"]
    crate_lib = crate_files[f"{crate['name']}-{crate['version']}/src/lib.rs"].decode("utf-8", "replace")
    for snippet in (
        'max_cstack_size: 1000000',
        'use_longjmp: false',
        'enable_codegen: false',
        'vector_size: 3',
        '.std("c++17")',
        '.define("LUAI_MAXCSTACK"',
        '.define("LUA_VECTOR_SIZE"',
        '.define("LUA_API", "extern \\"C\\"")',
        'config.define("LUAU_ENABLE_ASSERT", None)',
        '"-fno-math-errno"',
    ):
        check(snippet in crate_lib, f"linked build setting differs in crate source: {snippet}")
    game_mod = (Path(root) / "src/game/mod.rs").read_text(encoding="utf-8")
    check(".set_optimization_level(0)" in game_mod and ".set_debug_level(1)" in game_mod,
          "Game compiler settings differ in src/game/mod.rs")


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


def read_archive_bytes(data, manifest):
    return read_tar_bytes(data)


def find_crate(manifest, root=ROOT, crate_archive=None):
    crate = manifest["crate"]
    package = f"{crate['name']}-{crate['version']}"
    cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    if crate_archive is None:
        candidates = list((cargo_home / "registry" / "cache").glob(f"*/{package}.crate"))
        check(candidates, f"missing cached crate archive for {package}")
        crate_archive = sorted(candidates)[0]
    crate_archive = Path(crate_archive)
    check(crate_archive.is_file(), f"missing crate archive: {crate_archive}")
    data = crate_archive.read_bytes()
    check(sha256(data) == crate["checksum"], f"crate archive checksum changed: {crate_archive}")
    sources = [p for p in (cargo_home / "registry" / "src").glob(f"*/{package}") if p.is_dir()]
    source_dir = sorted(sources)[0] if sources else None
    return read_tar_bytes(data), source_dir


def verify(archive_path, root=ROOT, crate_archive=None, manifest_file=None):
    root = Path(root)
    manifest = load_manifest(manifest_file or manifest_path())
    by_id, counts = validate_manifest(manifest)
    verify_fixture(manifest, root)
    verify_notices(manifest, root)
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    packages = [p for p in lock["package"] if p["name"] == manifest["crate"]["name"]]
    check(len(packages) == 1, "locked luau0-src package missing or duplicated")
    check(packages[0]["version"] == manifest["crate"]["version"], "locked crate version changed")
    check(packages[0]["checksum"] == manifest["crate"]["checksum"], "locked crate checksum changed")
    archive_bytes = open_archive(archive_path, manifest)
    files = read_archive_bytes(archive_bytes, manifest)
    crate_files, source_dir = find_crate(manifest, root, crate_archive)
    luau = verify_crate(manifest, crate_files, source_dir, root)
    diffs = verify_upstream_sources(manifest, files, luau)
    verify_build_config(manifest, files, crate_files, root)
    checked = verify_corpus(manifest, files, root)
    skipped = [c for c in manifest["corpus"]["cases"] if c["class"] in ("upstream_only", "expected_ax_rejection")]
    return {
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


def report(result):
    counts = result["counts"]
    print("verified Luau 0.748 conformance inputs:")
    print("  " + ", ".join(f"{name}={counts[name]}" for name in CLASSES))
    source = result["source"]
    print(f"  sources: {source['identical']} identical common files + {len(source['extra'])} Custom files")
    print("  shared fragments: " + ", ".join(result["fragments"]))
    for case in result["skipped"]:
        print(f"  {case['class']}: {case['id']}: {case['reason']}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    verify_parser = sub.add_parser("verify", help="verify pinned archive, crate provenance, corpus and manifest")
    verify_parser.add_argument("--archive", default=ROOT / "target" / "ax-upstream-339" / "luau-748.tar.gz")
    verify_parser.add_argument("--crate-archive")
    verify_parser.add_argument("--manifest", default=manifest_path())
    manifest_parser = sub.add_parser("manifest", help="validate the tracked manifest and files only (no cache)")
    manifest_parser.add_argument("--manifest", default=manifest_path())
    ref = sub.add_parser("reference", help="build and run upstream Luau.Conformance separately")
    ref.add_argument("--archive", default=ROOT / "target" / "ax-upstream-339" / "luau-748.tar.gz")
    ref.add_argument("--manifest", default=manifest_path())
    ref.add_argument("--jobs", type=int)
    args = parser.parse_args(argv)
    try:
        if args.command == "verify":
            result = verify(args.archive, manifest_file=args.manifest, crate_archive=args.crate_archive)
            report(result)
        elif args.command == "manifest":
            manifest = load_manifest(args.manifest)
            _, counts = validate_manifest(manifest)
            verify_fixture(manifest)
            verify_notices(manifest)
            print("manifest ok: " + ", ".join(f"{name}={counts[name]}" for name in CLASSES))
        else:
            result = reference(args.archive, args.manifest, args.jobs)
            print(json.dumps(result, indent=2))
    except (ConformanceError, OSError) as error:
        print(f"conformance: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
