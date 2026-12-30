"""Check a fresh native release build (-v); never publish the raw Cargo log."""
import json
import re
import shlex
import subprocess
import sys
from pathlib import Path


PAIR = {"parry2d", "parry3d"}
CHECK = PAIR | {"glam", "glamx"}
COMMON = set("alloc default downcast-rs ena enhanced-determinism f32 hashbrown indexmap required-features slab smallvec spade std".split())


def output(*args):
    return subprocess.check_output(args, encoding="utf-8").strip()


def check(condition, message):
    if not condition:
        raise ValueError(message)


def inspect(crate, args, features):
    # Only the baseline release codegen flags. In particular no per-dependency
    # target, target-cpu, target-feature, LLVM, response-file or custom cfg.
    codegen, cfg = [], []
    for i, arg in enumerate(args):
        if arg == "-C":
            value = args[i + 1]
            check(re.fullmatch(r"opt-level=3|embed-bitcode=no|strip=debuginfo|metadata=[0-9a-f]+|extra-filename=-[0-9a-f]+", value), crate + ": unexpected codegen flag")
            codegen.append(value)
        elif arg == "--cfg":
            cfg.append(args[i + 1])
        else:
            check(not arg.startswith(("-C", "-Z", "--codegen", "--target", "--cfg", "@")), crate + ": unexpected compiler option")
    check("opt-level=3" in codegen, crate + ": not a release build")
    check(sorted(cfg) == sorted(f'feature="{f}"' for f in features), crate + ": rustc/tree feature mismatch")
    # Preserve argument order and linkage identities, not build roots, local
    # toolchain paths or the registry location. Never archive the raw log.
    argv = []
    for arg in args:
        if "/" in arg or "\\" in arg:
            prefix = arg.split("=", 1)[0] + "=" if re.match(r"^\w+=", arg) else ""
            arg = prefix + "<path>/" + re.split(r"[/\\]", arg)[-1]
        argv.append(arg)
    return argv


def profile(log):
    compiler = output("rustc", "-vV")
    host, = re.findall(r"^host: (.+)$", compiler, re.M)
    check(host in {"x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"}, "unqualified host")
    manifest = json.loads(output("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
    package, = (p for p in manifest["packages"] if p["name"] == "ax-core")
    pins = [d for d in package["dependencies"] if d["name"] in PAIR]
    check(len(pins) == 2 and {d["name"] for d in pins} == PAIR and all(
        d["req"] == "=0.31.1" and "enhanced-determinism" in d["features"] and d["kind"] is None for d in pins
    ), "expected matching exact Parry pins")
    tree = output("cargo", "tree", "--locked", "--target", host, "-p", "ax-core", "-e", "normal,build", "--prefix", "none", "--format", "{p} {f}")
    resolved = {}
    for line in tree.splitlines():
        name = line.partition(" ")[0]
        if name not in CHECK:
            continue
        _, version, names = line.removesuffix(" (*)").split()
        features = names.split(",")
        if name in PAIR:
            expected = COMMON | ({"dim2"} if name == "parry2d" else {"dim3", "rstar"})
            check(version == "v0.31.1" and set(features) == expected, name + ": unqualified version or features")
        else:
            check("scalar-math" in features and "fast-math" not in features, name + ": expected scalar math")
        record = {"version": version, "features": features}
        check(resolved.setdefault(name, record) == record, name + ": multiple variants")
    check(resolved.keys() == CHECK, "missing scalar dependencies")
    commands = {}
    for line in log.splitlines():
        if not line.lstrip().startswith("Running `") or " --crate-name " not in line:
            continue
        command = line.split("`", 1)[1].removesuffix("`")
        name = command.split(" --crate-name ", 1)[1].split()[0]
        if name not in CHECK:
            continue
        check(name not in commands, name + ": multiple compilations")
        args = shlex.split(re.sub(r'\\(?!")', '/', command))
        check(args[0].endswith(("rustc", "rustc.exe")) and args[1] == "--crate-name", name + ": unexpected driver")
        commands[name] = inspect(name, args, resolved[name]["features"])
    check(commands.keys() == CHECK, "missing rustc evidence; use a fresh release target directory")
    cfg = output("rustc", "--print", "cfg", "--target", host, "-C", "opt-level=3")
    return {"compiler": compiler, "host": host, "target_cfg": cfg.splitlines(), "resolved": resolved, "rustc": commands}


if __name__ == "__main__":
    build, test, report, trace = map(Path, sys.argv[1:])
    evidence = profile(build.read_text(encoding="utf-8"))
    data = test.read_text(encoding="utf-8")
    records = re.findall(r"AX-QUERIES (\{.*\})", data)
    check("test result: ok. 3 passed; 0 failed;" in data, "missing release observation")
    results = [json.loads(record) for record in records]
    expected = ["box-ray-v2", "ball-ray-v1", "ball-v1", "box-sweep-v1", "box-group-v1",
                "capsule-ray-v1", "capsule-sweep-v1", "capsule-group-v1", "hull-reach-v1", "gate-v1"]
    check([r["profile"] for r in results] == expected, "missing query profile")
    for result in results:
        check(result["straight"] == result["corrected"] and len(result["straight"]) == 28
              and len(result["prediction"]) == 26, "incomplete replay: " + result["profile"])
        print(evidence["host"], result["profile"], result["rom"], result["work"])
    report.write_text(json.dumps(evidence, indent=2), encoding="utf-8")
    trace.write_bytes(("\n".join(records) + "\n").encode())
