"""Opt-in pickup-unlit-v1. Run from the checkout with a fresh evidence directory."""
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

SIZES = [(640, 256), (768, 320)]
SESSION = dict(version=1, mode='pickup-duel', player_count=2, slots=[1, 2], teams=[1, 2],
               seed=2, params={'spawn_distance': 2}, starting_saves=[None, None])
BOTH = b''.join(struct.pack('<QQQ20x', 1, p == 'P', 0) for p in 'PPHH')


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_pickup_inputs(play):
    (play / 'session.json').write_text(json.dumps(SESSION))
    (play / 'move.json').write_text('{"version":1,"actions":[{"name":"move","kind":"button"}]}')
    (play / 'both.bin').write_bytes(BOTH)


def run_pickup(player, play, *, mode, out, backend='', cart='game', code=0):
    result = subprocess.run([player, mode, cart + '.axrom', '--session', 'session.json', '--ticks', '2',
                             '--input-schema', 'move.json', '--inputs', 'both.bin', '--out', out],
                            cwd=play, timeout=45, env=dict(os.environ, WGPU_BACKEND=backend.lower()) if backend else None)
    report = json.loads((play / out / 'report.json').read_bytes())
    assert report['exit'] == result.returncode == code, (out, report.get('reason'))
    return report


def pickup_trace(report, binary, rom, *, mode):
    assert report['exit'] == 0 and not report['partial'] and report['last_confirmed'] == 1 and report['forward'] == 2
    identity = report['identity']
    if mode in ('run', 'draw'):
        expected = ['cpu_game', 'draw_rects'] if mode == 'draw' else ['cpu_game']
        assert identity['required'] == identity['effective'] == expected, (mode, 'capabilities')
        if mode == 'draw':
            views = report.get('views')
            assert isinstance(views, list) and len(views) == SESSION['player_count'], (mode, 'views')
            for view in views:
                assert isinstance(view, dict) and type(view.get('slot')) is int, (mode, 'slot')
                assert isinstance(view.get('rects'), list), (mode, 'rects')
            assert [view['slot'] for view in views] == SESSION['slots'], (mode, 'slots')
        else:
            assert 'views' not in report, (mode, 'views')
    assert identity['player_sha256'] == binary, 'player_sha256'
    assert identity['rom_sha256'] == rom, 'rom_sha256'
    assert identity['inputs_sha256'] == digest(BOTH), 'inputs_sha256'
    result = report['result']
    assert result['tick'] == 1 and result['outcome']['values'] == {'1': 1, '2': 0}
    return result, identity['context_sha256'], identity['rules_sha256'], identity['mesh']


def display(linear):
    half = struct.unpack('<e', struct.pack('<e', linear))[0]
    value = half / (1 + half)
    return round(255 * (12.92 * value if value <= .0031308 else 1.055 * value ** (1 / 2.4) - .055))


def reference(width, height, tick, variant):
    # Analytic diamond silhouettes, independent of the ROM decoder, shader and indices.
    # Vertical extent 2 m; centres at +/- .25 m. No pixel centre lies on an edge.
    clear = bytes([*map(display, (.024, .031, .044)), 255])
    on = display(1)
    red = bytes([on, 0, 0, 255])
    near = [bytes([0, on, on, 255]), bytes([0, on, 0, 255])]
    result = bytearray()
    coverage = [0, 0, 0]  # near only, overlap, far only per complete frame
    for y in range(height):
        v = 1 - (2*y + 1) / height
        top = .375 if variant == 'flat' or (variant == 'short' and v > 0) else .75
        for x in range(width):
            u = (2*(x % (width//2)) + 1 - width//2) / height
            a = tick == 0 and 2*abs(u + .25) + abs(v)/top < 1
            b = 2*abs(u - .25) + abs(v)/top < 1
            if a or b:
                coverage[1 if a and b else 0 if a else 2] += 1
            if a and not (b and variant == 'behind'):
                result.extend(near[x // (width//2)])
            else:
                result.extend(red if b else clear)
    return bytes(result), coverage


def compare(actual, expected, width):
    assert len(actual) == len(expected)
    # One display code for sRGB conversion/half rounding, exact alpha. No mask.
    errors = bytes(abs(a-b) for a, b in zip(actual, expected))
    worst = max(errors)
    i = errors.index(worst)
    bad = sum(e > (0 if j % 4 == 3 else 1) for j, e in enumerate(errors))
    return dict(bad_channels=bad, maximum=worst, xy_channel=[i//4 % width, i//4//width, i%4],
                observed=actual[i], expected=expected[i])


def verify(play, variant, binary, modes):
    reports = {m: json.loads((play / m / 'report.json').read_bytes())
               for m in modes}
    cpu = reports['run']
    rom = digest((play / 'game.axrom').read_bytes())
    baseline = pickup_trace(cpu, binary, rom, mode='run')
    for mode in modes[1:]:
        r = reports[mode]
        assert pickup_trace(r, binary, rom, mode=mode) == baseline, mode
        if not mode.startswith('check-'):
            continue
        g = r['graphics']
        assert g['mesh_uploads'] == 1 and g['mesh_bytes'] == 108
        assert g['upload_charges']['planned_graphics']['live'] == 108
        assert all(pool['live'] == 0 for pool in g['unloaded'].values())
        assert mode != 'check-window' or g['resize_ack']
        assert len(r['artifacts']) == 4
        assert {p.name for p in (play / mode).glob('*.raw')} == {f'frame-{n}.raw' for n in range(1, 5)}
        print(variant, mode, {k: g[k] for k in ('adapter', 'backend', 'driver', 'driver_info', 'format', 'setup_us', 'unloaded')})
    for n in range(4):
        width, height = SIZES[n//2]
        tick = n % 2
        expected, coverage = reference(width, height, tick, variant)
        (play / f'expected-{n+1}.rgba').write_bytes(expected)
        wrong = reference(width, height, tick, 'base')[0] if variant != 'base' else None
        images = []
        for mode in modes[2:]:
            r = reports[mode]
            a = r['artifacts'][n]
            f = a['frame']
            assert f['submission'] == n+1 and f['size'] == [width, height] and f['tick'] == tick
            assert f['presented'] == (mode == 'check-window') and a['complete']
            assert f['views'] == 2 and f['instances'] == 4-2*tick and f['indexed_draws'] == 2
            assert f['bind_groups'] == 4 and a['path'] == f'frame-{n+1}.raw'
            pixels = (play / mode / a['path']).read_bytes()
            assert digest(pixels) == a['sha256'] and len(pixels) == a['bytes'] == width * height * 4
            assert r['graphics']['format'] in ('Bgra8UnormSrgb', 'Rgba8UnormSrgb')
            if r['graphics']['format'] == 'Bgra8UnormSrgb':
                pixels = bytearray(pixels)
                pixels[0::4], pixels[2::4] = pixels[2::4], pixels[0::4]
            images.append(pixels)
            observed = compare(pixels, expected, width)
            print(variant, mode, n+1, coverage, f['submit_ns'], f['gpu_ns'], a['sha256'], observed)
            assert not observed['bad_channels']
            if wrong is not None and (tick == 0 or variant in ('short', 'flat')):
                rejected = compare(pixels, wrong, width)
                print('base reference must reject', rejected)
                assert rejected['bad_channels'] > 0
        if 'check-window' in modes:
            assert not compare(*images, width)['bad_channels']
    return cpu['identity']


def pack_pickup(source, expected_size=84):
    path = source / 'mesh.gltf'
    doc = json.loads(path.read_bytes())
    uri = doc['buffers'][0].pop('uri')
    assert uri == 'mesh.bin'
    text = json.dumps(doc, separators=(',', ':')).encode()
    text += b' ' * (-len(text) % 4)
    data = (source / 'mesh.bin').read_bytes()
    assert len(data) == doc['buffers'][0]['byteLength'] == expected_size
    data += b'\0' * (-len(data) % 4)
    header = struct.pack('<4s3I4s', b'glTF', 2, 28 + len(text) + len(data), len(text), b'JSON')
    (source / 'mesh.glb').write_bytes(header + text + struct.pack('<I4s', len(data), b'BIN\0') + data)
    path.unlink()
    (source / 'mesh.bin').unlink()


def main(root, gltf=False):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    root.mkdir()
    suffix = '.exe' if sys.platform == 'win32' else ''
    player = Path('target/release/ax-console' + suffix).resolve()
    exporter = player.with_name('ax-devkit' + suffix)
    binary = digest(player.read_bytes())
    print('Console', binary, 'exporter', digest(exporter.read_bytes()))
    modes = ('run', 'draw', 'check-texture')
    if not gltf:
        modes += ('check-window',)
    for case in (('base', 'flat', 'glb-base', 'glb-flat') if gltf else ('base', 'behind', 'short')):
        print('case', case, flush=True)
        variant = case.removeprefix('glb-')
        play = root / case
        play.mkdir()
        source = root / 'source'
        shutil.copytree('examples/pickup', source)
        if gltf:
            (source / 'mesh.json').unlink()
            path = source / 'ax.toml'
            name = 'mesh.glb' if case.startswith('glb-') else 'mesh.gltf'
            path.write_bytes(f'mesh_source="{name}"\n'.encode() + path.read_bytes())
            if variant == 'flat':
                path = source / 'mesh.gltf'
                path.write_bytes(path.read_bytes().replace(b'0.75', b'0.375'))
            if name == 'mesh.glb':
                pack_pickup(source)
        if variant == 'behind':
            path = source / 'main.luau'
            path.write_bytes(path.read_bytes().replace(b'-0.25, 0, 1, tint', b'-0.25, 0, -1, tint'))
        if variant == 'short':
            path = source / 'mesh.json'
            path.write_bytes(path.read_bytes().replace(b'[0, 0.75, 0]', b'[0, 0.375, 0]'))
        subprocess.run([exporter, 'export', 'source', 'build.axrom'], cwd=root, check=True, timeout=30)
        (root / 'build.axrom').rename(play / 'game.axrom')
        shutil.rmtree(source)
        write_pickup_inputs(play)
        for mode in modes:
            subprocess.run([player, mode, 'game.axrom', '--session', 'session.json', '--ticks', '2',
                            '--input-schema', 'move.json', '--inputs', 'both.bin', '--out', mode],
                           cwd=play, timeout=45, check=True)
        identity = verify(play, variant, binary, modes)
        if gltf:
            y = .375 if variant == 'flat' else .75
            expected = struct.pack('<15f12I', 0,y,0, -.5,0,0, 0,-y,0, .5,0,0, 0,0,.25,
                                   0,1,4, 1,2,4, 2,3,4, 3,0,4)
            assert identity['mesh'] == dict(id='pickup', vertices=5, indices=12,
                                            bounds=[[-.5,-y,0],[.5,y,.25]], geometry_sha256=digest(expected))
        if case != variant:
            assert (play / 'game.axrom').read_bytes() == (root / variant / 'game.axrom').read_bytes()
        print(case, identity['rom_sha256'])
        if variant == 'base':
            original = identity
        else:
            assert (identity['mesh'] != original['mesh']) == (variant in ('short', 'flat'))
            assert (identity['rules_sha256'] != original['rules_sha256']) == (variant == 'behind')
    print('pickup-gltf-texture PASS' if gltf else 'pickup-unlit-v1 PASS')


if __name__ == '__main__':
    if len(sys.argv) < 2 or sys.argv[2:] not in ([], ['--gltf-texture']):
        sys.exit('usage: mesh_check.py NEW_DIRECTORY [--gltf-texture]')
    main(Path(sys.argv[1]).resolve(), bool(sys.argv[2:]))
