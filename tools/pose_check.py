"""pickup-pose-v2. Precompute independent marker silhouettes before opening a GPU."""
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys

from mesh_check import SESSION, SIZES, digest, display

# Centred marker triangles, independently specified in metres. The camera looks
# along -Z with vertical extent 2, one sample, two equal side-by-side views.
MARKERS = [(-.42, -.20), (.42, -.15), (.22, .29)]
OFFSETS = [(-.08, -.04), (.08, -.04), (0, .08)]
TIMES = [(None, .25), (.75, 2.25)]
CLEAR = bytes([*map(display, (.044, .031, .024)), 255])  # BGRA, like CYAN
CYAN = bytes([display(1), display(1), 0, 255])  # BGRA


def position(x, y, marker, t, four):
    if t is None:
        return x, y
    # Closed form for the specific two-second segment, not a matrix sampler.
    u = (t - .25) / 2
    a = math.pi * u / 2
    tx, ty = (-.15, .04) if t < 1.25 else (.10, -.10)
    root = x + .2, y
    if marker:
        s = min(1, (t - .25) / 1.5) * .3
        lift = .8*u - .9*u*u + .2*u**3
        child = (.4 + (x - .2)*(1+s), lift + y*(1-s))
        if marker == 2 and four:
            # 10% child, 20% +X, 30% +Y, 40% -X. Joint 4 must participate.
            x, y = .1*child[0] + .9*root[0] - .04, .1*child[1] + .9*root[1] + .09
        else:
            x, y = child
    else:
        x, y = root
    return tx + x*math.cos(a) - y*math.sin(a), ty + x*math.sin(a) + y*math.cos(a)


def reference(width, height, tick, four, wrong=False):
    image = bytearray(CLEAR * (width*height))
    edges = set()
    centers = []
    vertices = []
    for slot, t in enumerate(TIMES[tick]):
        if wrong and t == .75:
            t = .25
        for i, (x, y) in enumerate(MARKERS):
            def project(dx, dy):
                u, v = position(x+dx, y+dy, i, t, four)
                return (slot+.5)*width/2 + u*height/2, (1-v)*height/2
            centers.append(project(0, 0))
            p = [project(*d) for d in OFFSETS]
            vertices.extend(p)
            sides = [(a, b, math.dist(a, b)) for a, b in zip(p, p[1:] + p[:1])]
            xs, ys = zip(*p)
            for row in range(int(min(ys))-1, int(max(ys))+2):
                for col in range(int(min(xs))-1, int(max(xs))+2):
                    dist = min(((by-ay)*(col+.5-ax) - (bx-ax)*(row+.5-ay))/length
                               for (ax, ay), (bx, by), length in sides)
                    index = (row*width + col)*4
                    if abs(dist) <= .03:
                        edges.add(index)
                    if dist > 0:
                        image[index:index+4] = CYAN
    return image, edges, centers, vertices


def compare(raw, oracle, width):
    image, edges, centers, _ = oracle
    assert len(raw) == len(image)
    bad = worst = 0
    for j in range(0, len(raw), 4):
        pixel = raw[j:j+4]
        if pixel == image[j:j+4]:
            continue
        candidates = (CYAN, CLEAR) if j in edges else (image[j:j+4],)
        error = min(max(abs(pixel[c]-ref[c]) for c in range(3)) for ref in candidates)
        worst = max(worst, error)
        bad += error > 1 or pixel[3] != 255
    # Centroid of each isolated triangle inside its fixed neighbourhood.
    errors = []
    for x, y in centers:
        points = [(c+.5, r+.5) for r in range(int(y)-19, int(y)+20)
                  for c in range(int(x)-19, int(x)+20) if raw[4*(r*width+c)] > 150]
        if points:
            errors.append(math.dist((x, y), [sum(a)/len(a) for a in zip(*points)]))
        else:
            errors.append(math.inf)
    return bad, worst, max(errors)


def main(root):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    root.mkdir()
    player = (Path(os.environ.get('CARGO_TARGET_DIR', 'target')) / 'release' / ('ax-console.exe' if sys.platform == 'win32' else 'ax-console')).resolve()
    exporter = player.with_name('ax-devkit' + player.suffix)
    workloads = []
    for four in (False, True):
        play = root / ('four' if four else 'two')
        play.mkdir()
        source = root / 'source'
        shutil.copytree('examples/pickup', source)
        mesh = json.loads((source / 'pose.json').read_bytes())
        if four:
            skin = mesh['skin']
            for x, y in [(.2, 0), (0, .3), (-.2, 0)]:
                skin['joints'].append(dict(skin['joints'][0], parent=0, translation=[0,0,0],
                    channels=[dict(path='translation', interpolation='STEP', times=[0], values=[[x,y,0]])]))
            skin['influences'][6:] = [[[1,.1],[2,.2],[3,.3],[4,.4]]] * 3
        (source / 'mesh.json').write_text(json.dumps(mesh))
        entry = source / 'main.luau'
        entry.write_text(entry.read_text().split('    draw = function()')[0] + (source / 'pose.luau').read_text())
        subprocess.run([exporter, 'export', 'source', 'build.axrom'], cwd=root, timeout=30, check=True)
        (root / 'build.axrom').rename(play / 'game.axrom')
        shutil.rmtree(source)
        (play / 'session.json').write_text(json.dumps(SESSION))
        (play / 'move.json').write_text('{"version":1,"actions":[{"name":"move","kind":"button"}]}')
        (play / 'both.bin').write_bytes(b''.join(struct.pack('<QQQ20x', 1, p == 'P', 0) for p in 'PPHH'))
        cases = []
        for w, h in SIZES:
            for tick in (0, 1):
                oracle = reference(w, h, tick, four)
                wrong = reference(w, h, tick, four, True) if tick else None
                rigid = reference(w, h, tick, False) if four else None
                assert compare(oracle[0], oracle, w)[2] <= .65
                if wrong:
                    assert compare(oracle[0], wrong, w)[0] > 100
                if rigid:
                    assert compare(oracle[0], rigid, w)[0] > 50
                cases.append((w, h, tick, oracle, wrong, rigid))
                (play / f'expected-{len(cases)}.bgra').write_bytes(oracle[0])
                (play / f'expected-{len(cases)}.json').write_text(json.dumps(dict(
                    size=[w, h], seconds=TIMES[tick], centers=oracle[2], vertices=oracle[3],
                    edge_pixels=len(oracle[1]))))
        workloads.append((play, four, cases))
    for play, four, cases in workloads:
        for name in ('run', 'draw', 'Vulkan', 'Dx12'):
            mode = name if name in ('run', 'draw') else 'check-texture'
            subprocess.run([player, mode, 'game.axrom', '--session', 'session.json', '--ticks', '2',
                            '--input-schema', 'move.json', '--inputs', 'both.bin', '--out', name],
                           cwd=play, timeout=45, check=True, env=dict(os.environ, WGPU_BACKEND=name.lower()))
            report = json.loads((play / name / 'report.json').read_bytes())
            assert report['exit'] == 0 and not report['partial'] and report['last_confirmed'] == 1
            identity = report['identity']
            assert identity['rom_sha256'] == digest((play / 'game.axrom').read_bytes())
            assert identity['player_sha256'] == digest(player.read_bytes())
            assert identity['mesh']['vertices'] == 9 and report['result']['outcome']['values'] == {'1':1,'2':0}
            trace = (report['result'], *(identity[k] for k in ('inputs_sha256','context_sha256','rules_sha256')))
            if name == 'run':
                baseline = trace
            assert trace == baseline
            if mode != 'check-texture':
                continue
            g = report['graphics']
            print(play.name, identity['rom_sha256'], {k:g[k] for k in ('backend','adapter','driver','driver_info','setup_us','unloaded')})
            assert g['backend'] == name and g['format'] == 'Bgra8UnormSrgb'
            assert g['mesh_uploads'] == 1 and g['mesh_bytes'] == 9*44 + 9*4
            assert all(p['live'] == 0 for p in g['unloaded'].values())
            assert len(report['artifacts']) == len(cases)
            for item, (w, h, tick, oracle, wrong, rigid) in zip(report['artifacts'], cases):
                f = item['frame']
                assert f['tick'] == tick and f['size'] == [w,h] and f['indexed_draws'] == 2
                assert f['palette_bytes'] == 2*(5 if four else 2)*64
                assert f['frame_upload_bytes'] == 2*(96+72) + f['palette_bytes']
                raw = (play / name / item['path']).read_bytes()
                assert digest(raw) == item['sha256'] and item['complete']
                bad, worst, error = compare(raw, oracle, w)
                rejected = compare(raw, wrong, w)[0] if wrong else None
                print(name, w, tick, 'bad/worst/centroid_px/wrong_bad', bad, worst, error, rejected,
                      'upload/encode_ns/submit_ns/gpu_ns/mesh_pass_ns', f['frame_upload_bytes'], f['mesh_encode_ns'],
                      f['submit_ns'], f['gpu_ns'], f.get('mesh_pass_ns'), flush=True)
                assert bad == 0 and error <= .65 and (rejected is None or rejected > 100)
                if rigid:
                    rigid_bad = compare(raw, rigid, w)[0]
                    print('rigid control bad pixels', rigid_bad)
                    assert rigid_bad > 50
    print('pickup-pose-v2 PASS')


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve())
