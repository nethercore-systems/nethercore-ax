"""Check Game code and every hover example with the external Luau analyzer."""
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
local pose = ax.sample_pose("pilot")
local lamp: AXPoint = {position={0,3,0}, range=8}
local boxes: {{any}} = {{"box",1,1,{0,0},{1,1}}}
local walls: {{any}} = {{"box",1,1,{0,0,0},{1,1,1}}}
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
            'ax.input("slot")',
            "local _held: boolean = ax.input(1).buttons.held[1]",
            "local _seed: string = ax.session().seed",
            "ax.rect(0, 0, 1, 1)",
            'ax.sample_pose("pilot", "Run")',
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


if __name__ == "__main__":
    check(sys.argv[1])
