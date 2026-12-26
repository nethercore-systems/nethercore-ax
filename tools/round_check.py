"""Export the pickup round twice and check both split views. Use a fresh directory."""
import array
import json
import shutil
import struct
import subprocess
import sys
from pathlib import Path

from pickup_support import MOVE_SCHEMA, SESSION, digest, pack_pickup, recording, release_pair
from render_support import SIZES, compare, display, png


def round_result(scores):
    return dict(tick=179, outcome=dict(kind='scores', teams=False,
                                      values={'1': scores[0], '2': scores[1]}))


def expected(w, h, positions, scores, prompt, last_win):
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
        if last_win:
            fill(13 if last_win[0] else 105, 36, 6, 3, cyan if last_win[0] else gold)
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


def key_checks(root, play, exporter, run, tie):
    # Named clips share FLOAT time and translation but expand separately.
    project = shutil.copytree(root / 'flight', root / 'pair')
    entry = project / 'main.luau'
    # The key-limit case replaces both motions. Deliberately request their positions.
    game = entry.read_text()
    for key, slot in [('rise', 0), ('dive', 1), ('dash', 1)]:
        assert game.count(f', {key},') == 1
        game = game.replace(f', {key},', f', "clip-{slot}",')
    entry.write_text(game)
    kite = project / 'kite'
    doc = json.loads((kite / 'mesh.gltf').read_bytes())
    doc['animations'].pop()
    doc['animations'][1]['samplers'][0]['output'] = 5
    original = (kite / 'mesh.bin').read_bytes()
    manifest = project / 'ax.toml'
    text = manifest.read_text()
    # Reuse the samplers in a bank of shorter motions. Keep the expanded
    # 128 MiB boundary test independent of the compressed 16 MiB ROM limit.
    clips = 128
    doc['animations'].extend(dict(doc['animations'][i % 2], name=f'clip-{i}')
                             for i in range(2, clips))
    keys = (128 << 20) // (clips * 16)
    for n, too_large in ((keys, False), (keys+1, False), (keys+1, True)):
        if too_large:
            doc['animations'].extend(dict(clip, name='repeat'+str(i))
                                     for i, clip in enumerate(doc['animations'][:clips]))
        data = bytearray(original)
        data.extend(b'\0' * (-len(data) % 4))
        times = array.array('f', range(n))
        if sys.byteorder == 'big':
            times.byteswap()
        for i, values in enumerate((times.tobytes(), struct.pack('<fff', 0, .125, 0)*n), 4):
            doc['accessors'][i]['count'] = n
            doc['bufferViews'][i].update(byteOffset=len(data), byteLength=len(values))
            data.extend(values)
        doc['accessors'][4]['max'] = [n-1]
        doc['buffers'][0]['byteLength'] = len(data)
        (kite / 'mesh.bin').write_bytes(data)
        (kite / 'mesh.gltf').write_text(json.dumps(doc))
        for ext in ('gltf', 'glb'):
            if ext == 'glb':
                pack_pickup(kite, len(data))
            manifest.write_text(text.replace('kite/mesh.gltf', 'kite/mesh.'+ext))
            rom = root / (ext+'.axrom')
            proc = subprocess.run([exporter, 'export', project, rom], capture_output=True, timeout=60)
            if too_large:
                assert proc.returncode == 1 and b'expanded animation exceeds import allowance' in proc.stderr, proc
                assert digest(rom.read_bytes()) == exact
                rom.rename(play / rom.name)
                report = run(ext, ext, tie, (1, 0))
                assert report['graphics']['mesh_uploads'] == 2
            else:
                assert proc.returncode == 0, proc
                if ext == 'gltf':
                    exact = digest(rom.read_bytes())
                assert digest(rom.read_bytes()) == exact
            print(ext, n, len(doc["animations"]), proc.returncode, exact)


def texel_checks(root, play, exporter, run, tie):
    # The last two clipped destinations differ by one logical unit, not a tie.
    cases = [(n, 0, 1) for n in (4, 5, 6, 8)] + [(8, 0, w) for w in (8, 19, 41, 47, 55, 61)] + [
        (n, x, 2_000_000_000) for n in (4, 8) for x in (-999999900, -999999901)]
    bad = []
    for vertical in (False, True):
        name = 'rows' if vertical else 'columns'
        project = shutil.copytree(root / 'riders', root / name)
        colors = [bytes((30*k, 255-30*k, 100)) for k in range(8)]
        rows = b''.join(b'\0'+c for c in colors) if vertical else b'\0'+b''.join(colors)
        (project/'palette.png').write_bytes(png([], (1,8) if vertical else (8,1), rgb=True, filtered=rows))
        with (project/'ax.toml').open('a') as f:
            f.write('\n3 = "palette.png"\n')
        entry = project/'main.luau'
        # Draw after the race so vertical probes also cover the HUD rows.
        draws = []
        for i, (n, start, size) in enumerate(cases):
            args = (1,n,30+i,start,1,size) if vertical else (n,1,start,30+i,size,1)
            draws.append('    ax.sprite(3,0,0,%d,%d,%d,%d,%d,%d,0xffffffff)' % args)
        # Keep the split-screen texel and clip controls on both seats.
        text, end = entry.read_text().replace('ax.view("shared")', 'ax.view("split")').rsplit('\nend', 1)
        entry.write_text(text+'\n'+'\n'.join(draws)+'\nend'+end)
        rom = root / (name+'.axrom')
        subprocess.run([exporter, 'export', project, rom], check=True, timeout=30)
        rom.rename(play / rom.name)
        report = run(name, name, tie, (1, 0))
        assert all(p['live'] == 0 for p in report['graphics']['unloaded'].values())
        for art, (w, h) in zip(report['artifacts'][1::2], SIZES, strict=True):
            raw = (play/name/art['path']).read_bytes()
            frame = art['frame']
            assert art['complete'] and digest(raw) == art['sha256'] and len(raw) == w*h*4
            assert frame['tick'] == 179 and frame['size'] == [w, h] and frame['views'] == 2
            # Two clipped 24x32 riders per view plus the visible long axes.
            span = 256 if vertical else 320
            indices = 2*(24+32) + sum(min(span, 2*(x+size)) for n,x,size in cases if n > (5 if vertical else 4))
            assert frame['frame_upload_bytes'] == frame['hud']['instance_bytes'] + 2*4*indices
            assert frame['bind_groups'] == frame['hud']['batches'] + 3
            for seat in range(2):
                for i, (n, start, size) in enumerate(cases):
                    errors = []
                    for p in range(min(span, 2*(start+size))):
                        k = ((2*p+1-4*start)*n)//(4*size)
                        x,y = (60+2*i,p) if vertical else (p,60+2*i)
                        at = 4*((h//2-128+y)*w + seat*w//2+w//4-160+x)
                        if any(abs(a-b)>1 for a,b in zip(raw[at:at+3][::-1], colors[k], strict=True)):
                            errors.append(p)
                    if errors:
                        bad.append((name,w,seat,n,start,size,len(errors),errors[0],errors[-1]))
            print(name, report['graphics']['backend'], w, art['sha256'])
    assert not bad, bad


def main(root):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    console, exporter = release_pair()
    binary = digest(console.read_bytes())
    print('Console', binary, 'DevKit', digest(exporter.read_bytes()))
    root.mkdir()
    play = root / 'play'
    play.mkdir()
    (play / 'move.json').write_text(MOVE_SCHEMA)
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
            proc = subprocess.run([console, mode, 'one.axrom', '--session', session, '--ticks', '2',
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
        args = [console, mode, cart+'.axrom', '--session', 'session.json', '--ticks', str(ticks),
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
        ('split-riders', 'riders', ('ax.view("shared")', 'ax.view("split")'), set()),
        ('split-flight', 'flight', ('ax.view("shared")', 'ax.view("split")'), set()),
        ('solo', 'flight', None, {'gold', 'chase', 'dash', 'flag'}),
        ('reordered', 'flight', None, set()),
        ('swap', 'flight', ('rise, a', 'dive, a'), {'lead'}),
        ('region', 'riders', ('(seat-1)*8', '0'), {'gold'}),
        ('missing', 'riders', ('sprite(17', 'sprite(18'), {'cyan', 'gold', 'edge'}),
        ('outside', 'riders', ('(seat-1)*8', '9'), {'cyan', 'gold', 'edge'}),
    ]:
        project = root / source
        if cart == 'reordered':
            project = shutil.copytree(project, root / cart)
            path = project / 'kite/mesh.gltf'
            doc = json.loads(path.read_bytes())
            clips = doc['animations']
            clips[1]['name'] = clips[0]['name']
            clips[0], clips[1] = clips[1], clips[0]
            path.write_text(json.dumps(doc))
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
        views = 2 if cart.startswith('split-') else 1
        assert gpu['mesh_uploads'] == (2 if animated else 0)
        assert all(p['live'] == 0 for p in gpu['unloaded'].values())
        if not animated:
            assert gpu['mesh_bytes'] == 0 and all(not a['frame']['mesh_upload'] for a in report['artifacts'])
        for art, (w, h) in zip(report['artifacts'][1::2], SIZES, strict=True):
            f = art['frame']
            assert art['complete'] and f['tick'] == 179 and f['size'] == [w, h] and f['views'] == views
            assert f['instances'] == (4*views if animated else 0) and bool(f['indexed_draws']) == animated
            assert f['hud']['missing_sprite'] == (2*views if cart == 'missing' else 0)
            assert f['hud']['invalid_region'] == (2*views if cart == 'outside' else 0)
            raw = (play / cart / art['path']).read_bytes()
            assert digest(raw) == art['sha256'] and len(raw) == w*h*4
            for seat in range(views):
                # Centered 160x128 canvas at 2x. Solid interiors allow one sRGB rounding step.
                cx, cy = (2*seat+1)*w//(2*views), h//2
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
    texel_checks(root, play, exporter, run, tie)
    key_checks(root, play, exporter, run, tie)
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
                # Reset clears the score but keeps the first win until the rematch finishes.
                last_win = scores if scores != zero else result
                reference = expected(w, h, positions, scores, prompt, last_win)
                check = compare(data, reference, w)
                assert not check['bad_channels'], (name, w, check)
                print(name, w, a['sha256'], 'PASS')
                if label == 'again':
                    wrong = expected(w, h, positions, first, prompt, last_win)
                    diff = compare(data, wrong, w)['bad_channels']
                    assert diff > 0
                    print('wrong winner rejected:', diff, 'channels')
    assert digest(console.read_bytes()) == binary
    assert (original / 'main.luau').read_bytes() == entry
    for file in ('ax.toml', 'mesh.json', 'session.json'):
        assert (original / file).read_bytes() == (Path('examples/pickup') / file).read_bytes()
        assert (original / file).read_bytes() == (root / 'two' / file).read_bytes()


if __name__ == '__main__':
    main(Path(sys.argv[1]))
