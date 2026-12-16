"""Export the pickup round twice and check both split views. Use a fresh directory."""
import json
import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

from mesh_check import SESSION, SIZES, compare, digest, display


def recording(segments):
    data = bytearray()
    previous = 0
    for ticks, seats in segments:
        for _ in range(ticks):
            for seat in (1, 2):
                down, was = bool(seats & seat), bool(previous & seat)
                data.extend(struct.pack('<QQQ20x', down, down and not was, was and not down))
            previous = seats
    return data


def round_result(scores):
    return dict(tick=179, outcome=dict(kind='scores', teams=False,
                                      values={'1': scores[0], '2': scores[1]}))


def expected(w, h, positions, scores, prompt):
    # Independent 2x bitmap reference, including both views and the scene at the margins.
    clear = bytes([*map(display, (.024, .031, .044)), 255])
    image = bytearray(clear * (w*h))
    white, black = (255,)*3, (0,)*3
    cyan, gold = (0, 255, 255), (255, 231, 0)
    rows = [(2, 5, 5, 5, 2), (2, 6, 2, 2, 7), (7, 1, 7, 4, 7)]

    def fill(x, y, width, height, rgb):
        line = bytes((*rgb, 255)) * (2*width)
        for row in range(top+2*y, top+2*(y+height)):
            start = (row*w + left + 2*x)*4
            image[start:start+len(line)] = line

    def number(x, y, digit, color):
        for j, bits in enumerate(rows[digit]):
            for i in range(3):
                if bits & (4 >> i):
                    fill(x+2*i, y+2*j, 2, 2, color)

    def badges(x1, y1, x2, y2):
        fill(x1-7, y1-7, 14, 14, cyan)
        fill(x2-7, y2-7, 14, 14, gold)
        fill(x2-11, y2-3, 22, 6, gold)
        number(x1-3, y1-5, 1, black)
        number(x2-3, y2-5, 2, black)

    top = (h-256)//2
    for slot in range(2):
        left = slot*(w//2) + (w//2-320)//2
        fill(0, 0, 160, 128, (22, 34, 56))
        fill((8, 100)[slot], 31, 52, 2, white)
        for x, points in zip((44, 136), scores):
            if points:
                fill(x-36, 6, 52, 22, white)
            number(x, 12, points, black if points else white)
        badges(21, 17, 113, 17)
        fill(20, 49, 60, 2, (120, 129, 140))
        fill(80, 77, 60, 2, (120, 129, 140))
        badges(positions[0], 50, positions[1], 78)
        if scores == (0, 0):
            for y, span in enumerate((4, 4, 10, 10, 10, 14, 14, 14, 14, 10, 10, 10, 4, 4)):
                fill(80-span//2, 57+y, span, 1, white)
        if prompt:
            badges(54, 107, 106, 107)
            if prompt == 'release':
                for x in (54, 106):
                    for y, span in enumerate((2, 6, 10, 2)):
                        fill(x-span//2, 89+2*y, span, 2, white)
                    fill(x-1, 97, 2, 1, white)
            else:
                fill(75, 106, 10, 2, white)
                fill(79, 102, 2, 10, white)
                fill(71, 119, 19, 2, white)
                fill(88, 115, 2, 4, white)
                fill(73, 117, 2, 6, white)
                fill(75, 115, 2, 10, white)
    return image


def main(root):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    player = (Path(os.environ.get('CARGO_TARGET_DIR', 'target')) / 'release' / ('ax-console' + ('.exe' if sys.platform == 'win32' else ''))).resolve()
    exporter = player.with_name('ax-devkit' + player.suffix)
    binary = digest(player.read_bytes())
    print('Console', binary, 'DevKit', digest(exporter.read_bytes()))
    root.mkdir()
    play = root / 'play'
    play.mkdir()
    (play / 'move.json').write_text('{"version":1,"actions":[{"name":"move","kind":"button"}]}')
    for name in ('one', 'copy'):
        subprocess.run([exporter, 'copy', 'pickup', name], cwd=root, check=True, timeout=30)
    (root / 'copy').rename(root / 'two')
    original = root / 'one'
    entry = (original / 'main.luau').read_bytes()
    assert entry == Path('examples/pickup/round.luau').read_bytes()
    assert entry.count(b'local reward = 1') == 1
    (root / 'two/main.luau').write_bytes(entry.replace(b'local reward = 1', b'local reward = 2'))
    shutil.copyfile(original / 'session.json', play / 'session.json')
    assert json.loads((play / 'session.json').read_bytes()) == dict(SESSION, params={'spawn_distance': 60})
    for name in ('one', 'two'):
        rom = name + '.axrom'
        out = name + '-check'
        subprocess.run([exporter, 'check', name, out], cwd=root, check=True, timeout=30)
        (root / out / 'game.axrom').rename(play / rom)
        print(rom, digest((play / rom).read_bytes()))
    (play / 'bad.axrom').write_bytes((play / 'one.axrom').read_bytes()[:-1])

    for distance in (0, -1, 1, 2):
        session = f'distance-{distance}.json'
        (play / session).write_text(json.dumps(dict(SESSION, params={'spawn_distance': distance})))
        for mode in ('run', 'check-texture'):
            out = f'{mode}-{distance}'
            proc = subprocess.run([player, mode, 'one.axrom', '--session', session, '--ticks', '2',
                                   '--neutral', '--out', out], cwd=play, timeout=45)
            report = json.loads((play / out / 'report.json').read_bytes())
            assert proc.returncode == report['exit'] == (4 if distance <= 0 else 0), out
            assert report['result'] is None and report['forward'] == (0 if distance <= 0 else 2), out
            if distance <= 0:
                assert report['phase'] == 'load' and report['reason'] == 'guest_error', out
                assert not report['initialized'] and not report['artifacts'], out

    def run(cart, name, segments, result, mode='check-texture', error=0):
        data = recording(segments)
        ticks = len(data)//88
        path = name + '.bin'
        (play / path).write_bytes(data)
        args = [player, mode, cart+'.axrom', '--session', 'session.json', '--ticks', str(ticks),
                '--input-schema', 'move.json', '--inputs', path]
        if mode == 'run':
            args.append('--paced')
        proc = subprocess.run([*args, '--out', name], cwd=play, timeout=45)
        report = json.loads((play / name / 'report.json').read_bytes())
        assert proc.returncode == report['exit'] == error and report['partial'] == bool(error), name
        if error:
            assert report['reason'] == 'admission' and report['forward'] == 0 and not report.get('result')
            return
        assert report['forward'] == ticks and report['last_confirmed'] == ticks-1
        identity = report['identity']
        assert identity['player_sha256'] == binary and identity['inputs_sha256'] == digest(data)
        assert identity['rom_sha256'] == digest((play / (cart+'.axrom')).read_bytes())
        assert identity['hz'] == 120 and identity['paced'] == (mode == 'run')
        assert report['result'] == (round_result(result) if result else None), (name, report['result'])
        return report

    spawn, zero = (20, 140), (0, 0)
    tie = [(180, 3)]
    for cart in ('riders', 'flight'):
        subprocess.run([exporter, 'copy', cart, cart], cwd=root, check=True, timeout=30)
        subprocess.run([exporter, 'test', cart], cwd=root, check=True, timeout=60)
    for cart, source, edit, rejected in [
        ('riders', 'riders', None, set()), ('flight', 'flight', None, set()),
        ('return', 'riders', None, set()),
        ('solo', 'flight', None, {'gold', 'chase', 'dash', 'flag'}),
        ('swap', 'flight', ('"clip-0", a', '"clip-1", a'), {'lead'}),
        ('region', 'riders', ('(seat-1)*8', '0'), {'gold'}),
        ('missing', 'riders', ('sprite(17', 'sprite(18'), {'cyan', 'gold', 'edge'}),
        ('outside', 'riders', ('(seat-1)*8', '9'), {'cyan', 'gold', 'edge'}),
    ]:
        project = root / source
        if edit:
            project = shutil.copytree(project, root / cart)
            path = project / 'main.luau'
            text = path.read_text()
            assert text.count(edit[0]) == 1
            path.write_text(text.replace(*edit))
        rom = cart + '.axrom'
        subprocess.run([exporter, 'export', project.name, rom], cwd=root, check=True, timeout=30)
        (root / rom).rename(play / rom)
        report = run(cart, cart, [(180, 1)] if cart == 'solo' else tie, (1, 0))
        gpu = report['graphics']
        animated = source == 'flight'
        assert gpu['mesh_uploads'] == (2 if animated else 0)
        assert all(p['live'] == 0 for p in gpu['unloaded'].values())
        if not animated:
            assert gpu['mesh_bytes'] == 0 and all(not a['frame']['mesh_upload'] for a in report['artifacts'])
        for art, (w, h) in zip(report['artifacts'][1::2], SIZES, strict=True):
            f = art['frame']
            assert art['complete'] and f['tick'] == 179 and f['size'] == [w, h] and f['views'] == 2
            assert f['instances'] == (8 if animated else 0) and bool(f['indexed_draws']) == animated
            assert f['hud']['missing_sprite'] == (4 if cart == 'missing' else 0)
            assert f['hud']['invalid_region'] == (4 if cart == 'outside' else 0)
            raw = (play / cart / art['path']).read_bytes()
            assert digest(raw) == art['sha256'] and len(raw) == w*h*4
            for seat in range(2):
                # Centered 160x128 canvas at 2x. Solid interiors allow one sRGB rounding step.
                cx, cy = seat*w//2 + w//4, h//2
                def pixel(x, y):
                    i = 4*((cy+y)*w+cx+x)
                    return raw[i:i+3][::-1]
                clear = tuple(map(display, (.024, .031, .044)))
                marks = {'cyan': (110,-108,(40,232,255)), 'gold': (110,84,(255,179,42)),
                         'edge': (119,-108,(40,232,255)), 'clip': (120,-108,clear),
                         'digit': (137,-107,(255,255,255)), 'bar': (-150,0,clear)}
                if animated:
                    # Orthographic height 2. Rise, Dive, Dash and the second rig's horizontal Rise.
                    full, amber = display(1), display(170/255)
                    marks.update(lead=(-h//8,-h//16,(0,full,full)), chase=(h//8,3*h//32,(full,amber,0)),
                                 # Halfway from the flag center to its left tip, outside the solo pose.
                                 dash=(h//16,-3*h//16,(full,0,full)), flag=(-5*h//64,3*h//16,(full,full,full)))
                failed = {k for k,(x,y,rgb) in marks.items() if any(abs(i-j)>1 for i,j in zip(pixel(x,y),rgb,strict=True))}
                assert failed == rejected, (cart,w,seat,failed,{k:pixel(*marks[k][:2]) for k in failed})
            print(cart, w, art['sha256'], 'rejected landmarks', sorted(rejected))
    held = [(540, 3)]
    ready = held + [(1, 0), (30, 1)]
    reset = ready + [(1, 3)]
    again = reset + [(240, 3), (1, 0)]
    run('bad', 'refusal', tie, None, 'run', 3)
    for cart, points in [('one', 1), ('two', 2)]:
        first, second = (points, 0), (0, points)
        rematch = again + [(180, 2)]
        run(cart, cart+'-paced', rematch, first, 'run')
        for label, inputs, result, positions, scores, prompt in [
            ('neutral', [(360, 0)], None, spawn, zero, None),
            ('move', [(45, 1), (45, 3)], None, (50, 125), zero, None),
            ('left', [(180, 1)], first, (80, 140), first, 'release'),
            ('right', [(180, 2)], second, (20, 80), second, 'release'),
            ('tie', tie, first, (80, 80), first, 'release'),
            ('held', held, first, (80, 80), first, 'release'),
            ('wrong', [(180, 1), (360, 3)], first, (80, 140), first, 'release'),
            ('ready', ready, first, (80, 80), first, 'chord'),
            ('restart', reset, first, spawn, zero, 'release'),
            ('locked', reset + [(240, 3)], first, spawn, zero, 'release'),
            ('fresh', again, first, spawn, zero, None),
            ('again', rematch, first, (20, 80), second, 'release'),
        ]:
            name = cart+'-'+label
            report = run(cart, name, inputs, result)
            assert report['graphics']['format'] == 'Bgra8UnormSrgb'
            assert len(report['artifacts']) == 4
            for a, (w, h) in zip(report['artifacts'][1::2], SIZES, strict=True):
                frame = a['frame']
                assert a['complete'] and frame['views'] == 2 and frame['size'] == [w, h]
                assert frame['tick'] == report['last_confirmed']
                data = bytearray((play / name / a['path']).read_bytes())
                assert digest(data) == a['sha256'] and len(data) == w*h*4
                data[0::4], data[2::4] = data[2::4], data[0::4]
                reference = expected(w, h, positions, scores, prompt)
                check = compare(data, reference, w)
                assert not check['bad_channels'], (name, w, check)
                print(name, w, a['sha256'], 'PASS')
                if label == 'again':
                    wrong = expected(w, h, positions, first, prompt)
                    diff = compare(data, wrong, w)['bad_channels']
                    assert diff > 0
                    print('wrong winner rejected:', diff, 'channels')
    assert digest(player.read_bytes()) == binary
    assert (original / 'main.luau').read_bytes() == entry
    for file in ('ax.toml', 'mesh.json', 'session.json'):
        assert (original / file).read_bytes() == (Path('examples/pickup') / file).read_bytes()
        assert (original / file).read_bytes() == (root / 'two' / file).read_bytes()


if __name__ == '__main__':
    main(Path(sys.argv[1]))
