"""Check Game code and every hover example with the external Luau analyzer."""
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def check(analyzer):
    definitions = Path("docs/ax-game.d.luau")
    cmd = [analyzer, "analyze", "--platform=standard", f"--definitions=@AX={definitions}"]
    # The Console runs the same access probe in profile_access. Pickup is the
    # unmodified entry that 'ax-devkit copy pickup' puts in a new project.
    subprocess.run([*cmd, "tests/fixtures/access.luau", "examples/pickup/round.luau"], check=True)

    context = """--!strict
local seconds, t = 1, 1
local _inside: AXSweepHit = {id=7, fraction=0}
local rays: {AXRay} = {{origin={0,0}, direction={1,0}, distance=6,
    mask=1, exclude={}, limit=1, normal=true}}
local world = {1,0,0,0,1,0,0,0,1,0,0,0}
local options: AXMeshOptions = {materials={Panel={emission_scale=0}, [2]={tint=0xffffff}}}
ax.mesh("rack", world, nil, options)
ax.mesh("kite", world, nil, "Rise", seconds, options)
local pose = ax.sample_pose("pilot")
local lamp: AXPoint = {position={0,3,0}, range=8}
local boxes: {{any}} = {{"box",1,1,{0,0},{1,1}}}
local walls: {{any}} = {{"box",1,1,{0,0,0},{1,1,1}}}
local post = ax.record("post")
if post and post.shape then
    local sight: {AXRay} = {{origin={0,0,0}, direction={1,0,0}, distance=6,
        mask=1, exclude={}, limit=1, normal=true}}
    local scene: {AXShape} = {post.shape}
    ax.query_group({dimension=3, targets=scene, rays=sight})
    ax.query_group({dimension=3, targets={post.shape, {"ball",2,1,{0,0,0},1}}, rays=sight})
end
local hits = ax.query_group({dimension=2, targets=boxes, rays=rays})
if hits then
    local ray = hits[1]
    if ray then local _distance: number = ray.distance end
end
local casts: {AXRay | AXSweep} = {{origin={0,0,0}, direction={1,0,0}, distance=6,
    mask=1, exclude={}, limit=1, normal=true}}
"""
    for line in definitions.read_text(encoding="utf-8").splitlines():
        if line.strip().startswith("--- "):
            example, = re.findall(r"`([^`]+)`", line)
            context += example + "\n"

    with tempfile.TemporaryDirectory() as folder:
        src = Path(folder) / "game.luau"
        src.write_text(context, encoding="utf-8")
        result = subprocess.run([*cmd, src], capture_output=True, text=True)
        if result.returncode:
            sys.exit(f"Game hover examples\n{context}{result.stdout}{result.stderr}")

        errors = [
            "ax.inpt(1)",
            "local _targets: AXTargets = {dimension=3,targets={1,2}}",
            'ax.input("slot")',
            "local _held: boolean = ax.input(1).buttons.held[1]",
            "local _seed: string = ax.session().seed",
            "ax.rect(0, 0, 1, 1)",
            'ax.sample_pose("pilot", "Run")',
            'local _bad: AXMeshOptions = {materials={[1]={emission_scale="off"}}}',
            "local function point(h: AXSweepHit): {number} return h.source_point end",
            "local function target(h: AXSweepHit): {number} return h.target_point end",
            "local function normal(h: AXSweepHit): {number} return h.normal end",
            "fixture_session()",
            "editor_clock()",
            "project.read()",
        ]
        src.write_text("--!strict\n" + "\n".join(errors), encoding="utf-8")
        result = subprocess.run([*cmd, src], capture_output=True, text=True)
        output = result.stdout + result.stderr
        lines = {int(n) for n in re.findall(r"game\.luau\((\d+),\d+\): TypeError:", output)}
        for number, example in enumerate(errors, 2):
            if not result.returncode or number not in lines:
                sys.exit(f"Game expected a type error on {number}: {example}\n{output}")


def check_project(analyzer, kit):
    # Pulse already exercises real imports, audio and replay. Break two
    # recordings and a dormant strict call without changing the good export.
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)

        def run(*args, code=0):
            result = subprocess.run([kit, *args], cwd=root, capture_output=True, timeout=90)
            assert result.returncode == code, (args, result.stdout, result.stderr)
            return result.stdout

        run("copy", "pulse", "duel")
        project = root / "duel"
        run("export", "duel", "good.axrom")
        rom = (root / "good.axrom").read_bytes()

        def validate(*locations):
            saved = {f: f.read_bytes() for f in project.iterdir() if f.is_file()}
            report = json.loads(run("validate", "duel", "--luau-lsp", analyzer, "--json",
                                    code=int(bool(locations))))
            assert sorted(e["location"] for e in report["errors"]) == sorted(locations), report
            assert not report["skipped"] and (root / "good.axrom").read_bytes() == rom
            assert saved == {f: f.read_bytes() for f in project.iterdir() if f.is_file()}

        validate()
        entry = project / "main.luau"
        original = entry.read_bytes()
        entry.write_bytes(b"--@import aim sight\n" + original)
        sight = project / "sight.luau"
        # AX binds the first return value, or nil for a setup-only import.
        sight.write_bytes(b'--@module game 1\n--!strict\nassert(type(ax) == "table")\n')
        validate()
        sight.write_bytes(sight.read_bytes() + b'ax.mouse_mode("aim")\n')
        validate("sight.luau:4:15")
        # The linked alias binds from the start, even when declared later.
        sight.write_bytes(b"--@module game 1\n--!strict\nreturn function()\n    mode(false)\nend\n--@import mode init\n")
        (project / "init.luau").write_bytes(b"--@module game 1\n--!strict\nreturn function(x: string) return x end, 42\n")
        sounds = {name: (project / name).read_bytes() for name in ["bank.wav", "drive.wav"]}
        for name in sounds:
            (project / name).write_bytes(b"broken")
        issue = "sight.luau:4:10"
        validate(issue, *sounds)
        for name, data in sounds.items():
            (project / name).write_bytes(data)
            validate(issue, *(n for n in sounds if (project / n).read_bytes() == b"broken"))
        sight.write_bytes(sight.read_bytes().replace(b"mode(false)", b'mode("on")'))
        validate()
        sight.write_bytes(sight.read_bytes().replace(b'mode("on")', b'ax.mouse_mode("aim")'))
        validate("sight.luau:4:19")
        wrong = sight.read_bytes()
        sight.write_bytes(wrong.replace(b"--!strict", b"--!nocheck"))
        validate()
        # A multiline diagnostic should stay attached to one location.
        sight.write_bytes(b"--@module game 1\n--!strict\nlocal s = {x=1,y=0}\n"
                          b"local z: {x:number,y: string,q: number} = s\nreturn z\n")
        validate("sight.luau:4:43")
        sight.write_bytes(wrong.replace(b'"aim"', b'"captured"'))
        validate()
        run("export", "duel", "repaired.axrom")


if __name__ == "__main__":
    check(sys.argv[1])
    if len(sys.argv) == 3:
        check_project(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
