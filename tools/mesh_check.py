"""Check unlit Pickup, glTF textures, Room and optional allocation reports."""
import json
import shutil
import struct
import subprocess
import sys
from pathlib import Path

from pickup_support import digest, pack_pickup, pickup_trace, release_pair, write_pickup_inputs
from render_support import SIZES, compare, display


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


def room_landmarks(pixels, width, height, turned=False):
    # At z=4.8 the centre plane spans about 6.2 m vertically. Test interiors,
    # not raster edges. Channel order tolerates lighting and device rounding.
    def rgb(x, y):
        offset = 4 * (round(y * height / 256) * width + round(x * width / 640))
        b, g, r, _ = pixels[offset:offset+4]
        return r, g, b

    def gold(x, y):
        r, g, b = rgb(x, y)
        return r > g > b + 30

    if not all(gold(x, 124) for x in (160, 480)):
        return 'material'
    if not gold(184, 124):  # outside an 0.8 m box, inside the globe
        return 'mesh'
    r, g, b = rgb(68, 150)
    if not (b > g > r + 30):
        return 'transform'
    for x in (236, 404):
        r, g, b = rgb(x, 155)
        if not (r > b > g):
            return 'camera'
    north, south = rgb(160, 70), rgb(480, 70)
    if not (north[1] > north[0] and south[0] > south[1] > south[2]):
        return 'camera'
    # Roll about local Z exposes sky on the left and extends both silhouettes.
    # Perspective offsets from the seat centre scale with vertical resolution.
    wall = rgb(100, 65)
    def right(dx):
        return 160 + dx * height / 256 * 640 / width
    r, g, b = rgb(right(100), 150)
    assert (wall[1] > wall[0] + 30, gold(right(30), 130), r > b > g) == (
        not turned, turned, turned), (width, wall, rgb(right(30), 130), (r, g, b))
    return None


def winding(src, force_float):
    # A legal CCW face rounds to grid points (0,0), (3,2), (2,1): clockwise.
    # Offscreen faces set unit bounds for UNORM16 packing.
    points = [[0, 0, 0], [3.49/65535, 1.51/65535, 0], [1.51/65535, 1.49/65535, 0],
              [1, 1, 0], [.5, 1, 0], [.5, .5, 0]]
    for i in range(1, 9):
        x, y = .6 + .031*i, .52 + .021*i
        points.extend([[x, y, 0], [x+.005, y, 0], [x, y+.01, 0]])
    n = len(points)
    mesh = dict(positions=points, triangles=[[i, i+1, i+2] for i in range(0, n, 3)],
                normals=[[0, 0, 1]]*n, packing={'float': force_float},
                surface=dict(uv=[[0, 0]]*n, tangents=[[1, 0, 0, 1]]*n,
                             colors=[[1, 0, 0, 1], [0, 1, 0, 1], [0, 0, 1, 1]]*(n//3)))
    (src / 'mesh.json').write_text(json.dumps(mesh))
    path = src / 'main.luau'
    text = path.read_text()
    path.write_text(text[:text.index('local function draw()')] + '''local function draw()
    ax.mesh("pickup", {32767.5,0,0, 0,32767.5,0, 0,0,1, -1,-0.5,0}, {vertex_color=true, emission=0.28})
end
''' + text[text.index('return {sample = duel'):])


def check_front(pixels, w, h, force_float):
    for seat in range(2):
        groups = [[], [], []]
        for y in range(h):
            for x in range(seat*w//2, (seat+1)*w//2):
                k = 4*(y*w+x)
                rgb = pixels[k:k+3][::-1]
                _, mid, high = sorted(rgb)
                if high-mid > 60:  # exclude interpolated edges
                    groups[rgb.index(high)].append((x, y))
        assert min(map(len, groups)) >= 30
        (x, y), (u, v), (s, t) = [tuple(sum(a)/len(a) for a in zip(*g)) for g in groups]
        area = (u-x)*(t-y)-(v-y)*(s-x)
        print('RGB screen area', w, seat+1, area)
        # This tiny face reverses on the UNORM16 grid (+2.92 to -1).
        # Screen Y points down, so the two signs reverse again.
        assert area < 0 if force_float else area > 0


def room_winner(frame, w, h, seat, winner):
    # Both sizes use 2x text. Gauges anchor to the edges and the winning
    # digit starts 80 pixels left of center, 30 above the bottom.
    left = seat*(w//2)
    def white(x, y):
        i = 4*(y*w + left+x)
        return frame[i:i+4] == bytes([255]*4)
    assert white(8, 8) == (seat == 0) and white(w//2-152, 8) == (seat == 1)
    # The digit in the second cell of the winning name, including every
    # blank pixel. Wrong ink must fail even with an identical match result.
    mask = ((12, 14, 12, 12, 12, 12, 63, 0), (30, 51, 48, 28, 6, 51, 63, 0))[winner]
    return all(white(w//4-80+x, h-30+y) == bool(mask[y//2] & (1 << (x//2)))
               for y in range(16) for x in range(16))


def room(root, console, exporter, binary, require_allocations=False):
    unknown = set()

    def check_allocations(graphics, case, meshes, images):
        if 'mesh_allocations' not in graphics:
            unknown.add(graphics['backend'])
            return
        samples = graphics['mesh_allocations']
        assert graphics['backend'] == 'Vulkan' and samples, (case, graphics['backend'], samples)
        empty = dict(vertices=[0, 0], indices=[0, 0], images=[0, 0], skies=[0, 0], sky_placeholder=[0, 0])
        assert samples['before'] == samples['after'] == empty, (case, samples)
        live = samples['pending']
        assert live == samples['first'] == samples['last'], (case, samples)
        for label, count in [('vertices', meshes), ('indices', meshes), ('images', images),
                             ('skies', 0), ('sky_placeholder', 1)]:
            number, size = live[label]
            assert number == count and (size > 0 if count else size == 0), (case, label, live)

    overlap = ('ax.toml', 'translation = [1.7, 0.5, 0]',
               'translation = [0, 1.1, 0]\nscale = [0.8, 0.8, 0.8]')
    mapped = ('main.luau', 'emission = 0.28', 'emission = 0.28, base_map = 1')
    for case, edit in {
        'base': None,
        'turned': None,
        'top': None,
        'top-wide': ('ax.toml', '[1.5, 1.2, 0.75]', '[2, 1.2, 0.75]'),
        'top-rise': None,
        'top-dive': None,
        'reordered': ('ax.toml', 'block = "block/mesh.json"\nglobe = "globe/mesh.json"',
                      'globe = "globe/mesh.json"\nblock = "block/mesh.json"'),
        'narrow': None,
        'scale': ('ax.toml', '[1.5, 1.2, 0.75]', '[2, 1.2, 0.75]'),
        'shared': mapped,
        'black': mapped,
        'split': mapped,
        'omit': ('main.luau', '"plinth", "pickup", "cube"', '"plinth", "pickup"'),
        'mesh': ('ax.toml', 'mesh = "globe"', 'mesh = "block"'),
        'alias': overlap,
        'depth-tie': overlap,
        'material': ('ax.toml', '0xffbb18', '0x0011ff'),
        'transform': ('ax.toml', '[-1.6, 0, 0]', '[-3.6, 0, 0]'),
        'camera': ('main.luau', '{0, 400}', '{0, 0}'),
        'label': ('main.luau', 'names[s.winner]', 'names[3-s.winner]'),
        'front-float': None,
        'front-auto': None,
    }.items():
        play = root / case
        play.mkdir()
        front = case.startswith('front-')
        subprocess.run([exporter, 'copy', 'pickup' if front else 'room', 'source'], cwd=play, check=True, timeout=45)
        src = play / 'source'
        animated = case in ('top-rise', 'top-dive')
        if front:
            winding(src, case == 'front-float')
        else:
            assert b'ax-console check-texture' in (src / 'ROOM.txt').read_bytes()
        if case.startswith('top'):
            path = src / 'main.luau'
            path.write_bytes(path.read_bytes().replace(
                b'{0, 3, 5}, {0, 1, 0}, 5, 0.1, 30', b'{0, 100, 0.001}, {0, 0, 0}, 12, 0.1, 200'))
        if animated:
            subprocess.run([exporter, 'copy', 'flight', 'flight'], cwd=play, check=True, timeout=45)
            (play / 'flight/kite').rename(src / 'kite')
            shutil.rmtree(play / 'flight')
            manifest = src / 'ax.toml'
            text = manifest.read_text().replace('[meshes]', '[meshes]\nkite = "kite/mesh.gltf"')
            manifest.write_bytes((text + '''
[scene.records.signal]
kind = "marker"
mesh = "kite"
parent = "stand"
translation = [0, 2, 0]
rotation = [-0.70710678, 0, 0, 0.70710678]
scale = [6, 4, 1]
''').encode())
            clip = 'clip-0' if case == 'top-rise' else 'clip-1'
            path.write_bytes(path.read_text().replace('    local i = 1', f'''    local signal = ax.record("signal")
    ax.mesh(signal.mesh, signal.world, 0xff00ff, "{clip}", view.sample.travel[1] / distance)
    local i = 1''').encode())
        if case == 'turned':
            path = src / 'ax.toml'
            text = path.read_text()
            for name in ('north', 'pickup', 'cube'):
                section = f'[scene.records.{name}]'
                text = text.replace(section, section + '\nrotation = [0, 0, 0.38268343, 0.92387953]')
            path.write_bytes(text.encode())
        if edit == overlap:
            # Place the gold pickup and red cube on exactly the same faces.
            # Reversing triangle order alone requires a second index stream.
            mesh = json.loads((src / 'block/mesh.json').read_bytes())
            if case == 'depth-tie':
                mesh['triangles'].reverse()
            (src / 'globe/mesh.json').write_text(json.dumps(mesh))
        if case == 'narrow':
            path = src / 'globe/mesh.json'
            mesh = json.loads(path.read_bytes())
            for vertex in mesh['positions']:
                vertex[0] *= 0.5
            path.write_text(json.dumps(mesh))
        if edit == mapped:
            for folder in ('block', 'globe'):
                level = 0 if case == 'black' or (case == 'split' and folder == 'globe') else 224
                path = src / folder / 'mesh.json'
                mesh = json.loads(path.read_bytes())
                count = len(mesh['positions'])
                mesh['normals'] = [[0, 0, 1]] * count
                mesh['surface'] = dict(uv=[[0, 0]] * count, tangents=[[1, 0, 0, 1]] * count,
                                       images=dict(size=[1, 1], layers=[[[level, level, level, 255]]]))
                path.write_text(json.dumps(mesh))
        if edit:
            name, old, new = edit
            path = src / name
            data = path.read_bytes()
            assert data.count(old.encode()) == 1
            path.write_bytes(data.replace(old.encode(), new.encode()))
        select = [] if case == 'base' else ['--scenario', 'tie']
        subprocess.run([exporter, 'test', 'source', *select], cwd=play, check=True, timeout=60)
        stage, = play.glob('ax-test-*')
        for name in ('game.axrom', 'session.json', 'schema.json', 'inputs-0.bin', 'expect-0.json'):
            (stage / name).rename(play / name)
        if case == 'base':
            # Give the race lights 112 segments per lane. Holding three completed
            # frames leaves room to draw a camera, but not sixteen at maximum.
            manifest, game = src / 'ax.toml', src / 'main.luau'
            manifest.write_bytes(manifest.read_bytes().replace(b'[[2], [2, 1, 1]]', b'[[16]]'))
            game.write_bytes(game.read_bytes().replace(b'ax.view()', b'ax.view("grid")')
                             .replace(b'view.sample.path[view.slot]', b'view.sample.path[1] + 50*(view.slot - 1)')
                             .replace(b'for j = 1, 7 do', b'for j = 1, 112 do')
                             .replace(b'progress * 7 then', b'progress * 112 then')
                             .replace(b'(j-4)*0.8', b'(j-56.5)*0.05')
                             .replace(b'0.65,0,0, 0,0.18', b'0.04,0,0, 0,0.18'))
            seats = json.loads((play / 'session.json').read_bytes())
            seats.update(player_count=16, slots=list(range(1, 17)), teams=[None]*16, starting_saves=[None]*16)
            (play / 'seats.json').write_text(json.dumps(seats))
            subprocess.run([exporter, 'export', 'source', 'grid.axrom'], cwd=play, check=True, timeout=45)
            subprocess.run([console, 'check-texture', 'grid.axrom', '--session', 'seats.json',
                            '--local-slots', ','.join(map(str, seats['slots'])),
                            '--ticks', '2', '--neutral', '--out', 'grid'], cwd=play, check=True, timeout=60)
            grid = json.loads((play / 'grid/report.json').read_bytes())
            assert len(grid['artifacts']) == 4
            assert all(a['frame']['views'] == 16 and a['frame']['instances'] == 16*(8 + 4*112) for a in grid['artifacts'])
            assert all(pool['live'] == 0 for pool in grid['graphics']['unloaded'].values())
        shutil.rmtree(src)
        rom = digest((play / 'game.axrom').read_bytes())
        for mode, args in [('run', ['--ticks', '180', '--input-schema', 'schema.json', '--inputs', 'inputs-0.bin', '--expect', 'expect-0.json']),
                           ('check-texture', ['--ticks', '2', '--neutral'])]:
            subprocess.run([console, mode, 'game.axrom', '--session', 'session.json', *args, '--out', mode], cwd=play, check=True, timeout=60)
            report = json.loads((play / mode / 'report.json').read_bytes())
            identity = report['identity']
            assert identity['rom_sha256'] == rom and identity['player_sha256'] == binary
            assert identity['slots'] == 2 and identity['seed'] == 2
            assert json.loads((play / 'session.json').read_bytes())['slots'] == [1, 2]
            if mode == 'run':
                assert report['result']['tick'] == 179 and report['result']['outcome']['values'] == {'1': 1, '2': 0}
                assert identity['inputs_sha256'] == digest((play / 'inputs-0.bin').read_bytes())
                context = identity['context_sha256']
        assert identity['context_sha256'] == context
        g = report['graphics']
        meshes = 1 if front or case == 'alias' else 2 + animated
        expected_images = 2 if case == 'split' else int(edit == mapped)
        check_allocations(g, case, meshes, expected_images)
        if front:
            assert len(report['artifacts']) == 4 and g['format'] == 'Bgra8UnormSrgb'
            for n, artifact in enumerate(report['artifacts']):
                w, h = SIZES[n//2]
                assert artifact['frame']['size'] == [w, h] and artifact['frame']['tick'] == n%2
                pixels = (play / 'check-texture' / artifact['path']).read_bytes()
                assert len(pixels) == w*h*4 and digest(pixels) == artifact['sha256']
                check_front(pixels, w, h, case == 'front-float')
            continue
        assert g['format'] == 'Bgra8UnormSrgb' and g['mesh_uploads'] == meshes
        assert g['mesh_assets'] == 2 + animated and g['mesh_pipelines'] == 1 + animated
        if edit == overlap:
            assert g['mesh_bytes'] == meshes * (8*12 + 36*4) and g['image_bytes'] == 0
        elif edit == mapped:
            assert g['mesh_bytes'] == 20*64 + 96*4
            images = g['image_uploads'], g['image_bytes'], g['image_staging']
            assert images == ((2, 8, 512) if case == 'split' else (1, 4, 256)), (case, images)
            assert g['upload_charges']['planned_graphics']['live'] == g['mesh_bytes'] + 8
        else:
            assert g['mesh_bytes'] == 624 + animated*(4*44 + 6*4) and g['image_bytes'] == 0
        assert all(pool['live'] == 0 for pool in g['unloaded'].values())
        assert len(report['artifacts']) == 4
        for n, a in enumerate(report['artifacts']):
            f = a['frame']
            w, h = SIZES[n//2]
            assert f['size'] == [w, h] and f['tick'] == n%2 and f['views'] == 2
            # Each seat adds two rows of seven progress lights on both walls.
            # They share the block upload and follow the globe even without cube.
            assert f['instances'] == (14 if case == 'omit' else 16 + 2*animated) + 2*28
            assert f['indexed_draws'] == (2 if case in ('mesh', 'alias') else 6 + 2*animated)
            assert f['mesh_passes'] == 2 and f['pipeline_binds'] == f['view_uploads'] == 2 + 2*animated
            assert f['mesh_upload'] == (n == 0) and a['complete']
            pixels = (play / 'check-texture' / f'frame-{n+1}.raw').read_bytes()
            assert len(pixels) == w*h*4 and digest(pixels) == a['sha256']
            failed = room_landmarks(pixels, w, h, case == 'turned')
            if case in ('base', 'scale'):
                # Inside the extended diagonal only; keep clear of the silhouette.
                k = 4*(round(150*h/256)*w + round(51*w/640))
                b, green, r = pixels[k:k+3]
                assert (b > green > r + 30) == (case == 'scale'), (case, n, b, green, r)
            if edit == mapped:
                assert f['draws_by_map_count'] == [0, 16, 0, 0, 0]
                # In both views split must match shared on both blocks and black on the globe.
                for control, points in [('shared', [(68, 150), (236, 155), (404, 155), (572, 150)]),
                                        ('black', [(160, 124), (480, 124)])]:
                    if case == 'split':
                        original = (root / control / 'check-texture' / a['path']).read_bytes()
                    for x, y in points:
                        k = 4*(round(y*h/256)*w + round(x*w/640))
                        if case == 'split':
                            assert pixels[k-16:k+16] == original[k-16:k+16], (case, n, x, y)
                        else:  # Allow dark specular reflections.
                            assert (max(pixels[k:k+3]) > 100) == (case == 'shared'), (case, x, y, pixels[k:k+3])
            expected = {'omit': 'camera', 'narrow': 'mesh', 'black': 'material', 'split': 'material', 'mesh': 'mesh',
                        'material': 'material', 'transform': 'transform', 'camera': 'camera'}
            if edit == overlap:
                assert failed == 'mesh'  # Gold won in both views, as in submission order.
                if case == 'depth-tie':
                    assert pixels == (root / 'alias' / 'check-texture' / a['path']).read_bytes()
            else:
                assert failed == expected.get(case), (case, n, failed)
            if case in ('narrow', 'reordered', 'scale'):
                base = root / 'base'
                original = (base / 'check-texture' / a['path']).read_bytes()
                if case == 'reordered':
                    assert rom == digest((base / 'game.axrom').read_bytes()) and pixels == original
                else:
                    assert rom != digest((base / 'game.axrom').read_bytes())
                    # Compare entire prop interiors, excluding the edited prop.
                    for x in ([68, 236, 404, 572] if case == 'narrow' else [160, 236, 404, 480]):
                        k = 4*(round((124 if x in (160, 480) else 150)*h/256)*w+round(x*w/640))
                        assert pixels[k-16:k+16] == original[k-16:k+16]
        print(case, rom, context, 'landmarks:', failed or 'pass')
        if case == 'base' or case.startswith('top'):
            subprocess.run([console, 'check-texture', 'game.axrom', '--session', 'session.json',
                            '--ticks', '180', '--input-schema', 'schema.json', '--inputs',
                            'inputs-0.bin', '--spectator', '--out', 'spectator'], cwd=play, check=True, timeout=60)
            watch = json.loads((play / 'spectator/report.json').read_bytes())
            check_allocations(watch['graphics'], case, meshes, expected_images)
            assert watch['identity']['spectator'] and watch['identity']['context_sha256'] == context
            assert watch['result'] == json.loads((play / 'run/report.json').read_bytes())['result']
            assert len(watch['artifacts']) == 4
            for n, a in enumerate(watch['artifacts']):
                w, h = SIZES[n//2]
                assert a['frame']['views'] == 1 and a['frame']['instances'] == 8 + 28 + animated
                assert a['frame']['tick'] == (178, 179)[n%2] and a['frame']['size'] == [w, h]
                # The base camera culls all 28 lights. From overhead they
                # join the block run, leaving just blocks, globe and any kite.
                assert a['frame']['mesh_passes'] == 1
                assert a['frame']['indexed_draws'] == 2 + animated
                pixels = (play / 'spectator' / a['path']).read_bytes()
                assert len(pixels) == w*h*4 and digest(pixels) == a['sha256']
                if case != 'base':
                    # Same 12 m Top view as Workshop placed_viewport. A 1 mm
                    # offset over 100 m keeps +Y usable as up (<0.01 px drift).
                    for dx, dy, cyan in [(h//12, h//20, case == 'top-wide'), (h//10, h//30, True)]:
                        k = 4*((h//2-dy)*w + w//2-dx)
                        b, g, r = pixels[k:k+3]
                        assert (b > g > r + 30) == cyan, (case, w, dx, dy, b, g, r)
                    if animated:
                        # ±0.25 m along local Y, scaled by four, tipped onto -Z,
                        # then yawed 45 degrees about the stand at x=-1.6.
                        for d in (-0.7071, 0.7071):
                            k = 4*((h//2 + round(d*h/12))*w + w//2 + round((d-1.6)*h/12))
                            b, g, r = pixels[k:k+3]
                            assert (min(r, b) > g + 100) == ((d < 0) == (case == 'top-rise')), (case, w, d, b, g, r)
                    continue
                # Orthographic span is five metres: the cube centre is 1.7 m right.
                k = 4*((h//2)*w+w//2)
                b, g, r = pixels[k:k+3]
                assert r > g > b + 30
                k += 4*(round(1.7*h/5) + w*round(0.46*h/5))
                b, g, r = pixels[k:k+3]
                assert r > b > g
        if case in ('base', 'camera', 'label'):
            if case == 'base':
                (stage / 'inputs-1.bin').rename(play / 'inputs-1.bin')
            else:
                shutil.copyfile(root / 'base/inputs-1.bin', play / 'inputs-1.bin')
            for index, scores in enumerate(({'1': 1, '2': 0}, {'1': 0, '2': 1})):
                out = f'orbit-{index}'
                subprocess.run([console, 'check-texture', 'game.axrom', '--session', 'session.json',
                                '--ticks', '180', '--input-schema', 'schema.json', '--inputs',
                                f'inputs-{index}.bin', '--out', out], cwd=play, check=True, timeout=60)
                moved = json.loads((play / out / 'report.json').read_bytes())
                check_allocations(moved['graphics'], case, meshes, expected_images)
                assert moved['result']['outcome']['values'] == scores
                assert moved['identity']['context_sha256'] == context
                for n, (w, h) in enumerate(SIZES):
                    a = moved['artifacts'][2*n+1]
                    assert a['frame']['tick'] == 179 and a['frame']['size'] == [w, h]
                    frame = (play / out / a['path']).read_bytes()
                    still = (play / 'check-texture' / f'frame-{2*n+2}.raw').read_bytes()
                    for seat in (0, 1):
                        assert room_winner(frame, w, h, seat, index) == (case != 'label')
                        if case == 'label':
                            assert room_winner(frame, w, h, seat, 1-index)
                            continue
                        if case == 'camera':
                            # Same score, progress and lights. Only seat two
                            # starts at a different angle. Compare every pixel.
                            base = (root / 'base' / out / a['path']).read_bytes()
                            assert all(frame[i:i+2*w] == base[i:i+2*w]
                                       for i in range(0, 4*w*h, 4*w))
                            assert frame != base
                            break
                        x = (1+2*seat)*w//4
                        k = 4*(round(70*h/256)*w+x)
                        b, g, r = frame[k:k+3]
                        if seat:
                            assert b > r > g, (out, w, b, g, r)
                        elif index == 0:
                            assert b > g > r, (out, w, b, g, r)
                        else:
                            # The fixed camera sees three changes. Compare
                            # every other pixel, including the other lights.
                            masked = bytearray(frame)
                            gauge = (w//2 - 136, 30, 112, 4)
                            for x, y, width, height in [
                                gauge,
                                (w//4 - h*7//32, h*7//32, h*7//16, h//64+1),  # lamps
                                (w//4 - 96, h - 30, 192, 16),    # winner
                            ]:
                                for row in range(y, y+height):
                                    i = (row*w+x)*4
                                    if (x, y) == gauge[:2]:
                                        assert frame[i:i+4*width] != still[i:i+4*width]
                                    masked[i:i+4*width] = still[i:i+4*width]
                            assert all(masked[i:i+2*w] == still[i:i+2*w]
                                       for i in range(0, 4*w*h, 4*w))

    if unknown:
        sys.stdout.flush()
        message = 'Retained allocations UNKNOWN (not qualified): ' + ', '.join(sorted(unknown))
        if require_allocations:
            sys.exit(message)
        print(message, file=sys.stderr)
    else:
        print('Vulkan retained allocations PASS')


def main(root, gltf=False, check_room=False, require_allocations=False):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    root.mkdir()
    console, exporter = release_pair()
    binary = digest(console.read_bytes())
    print('Console', binary, 'exporter', digest(exporter.read_bytes()))
    if check_room:
        return room(root, console, exporter, binary, require_allocations)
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
        # The upper probe still hits the explicit proxy when the mesh shrinks.
        entry = source / 'main.luau'
        update = 'update = function()'
        game = entry.read_text()
        assert game.count(update) == 1
        entry.write_text(game.replace(update, update + '''
        local function probe(y, top)
            local box = {"box",5,1,{-0.75,-0.75,1},{0.25,top,1.25}}
            return assert(ax.query({"ray",3,{-0.25,y,4},{0,0,-1},8,{box},1,{},1}))[1]
        end
        local hit = probe(0.5625,0.75)
        assert(hit[1] == 2.75 and hit[2] == 5)
        assert(not probe(0.875,0.75) and not probe(0.5625,0.375))
        assert(not probe(0.875,0.375))
        '''))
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
            subprocess.run([console, mode, 'game.axrom', '--session', 'session.json', '--ticks', '2',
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
    # Return to the original export after the shorter mesh. Check exact pixels.
    play = root / 'base'
    subprocess.run([console, 'check-texture', 'game.axrom', '--session', 'session.json',
                    '--ticks', '2', '--input-schema', 'move.json', '--inputs', 'both.bin',
                    '--out', 'restored'], cwd=play, timeout=45, check=True)
    for n in range(1, 5):
        frame = f'frame-{n}.raw'
        assert (play / 'restored' / frame).read_bytes() == (play / 'check-texture' / frame).read_bytes()
    print('pickup-gltf-texture PASS' if gltf else 'pickup-unlit-v1 PASS')


if __name__ == '__main__':
    flags = sys.argv[2:]
    if (len(sys.argv) < 2 or sys.argv[1].startswith('--') or
            flags not in ([], ['--gltf-texture'], ['--room'], ['--room', '--require-allocations'])):
        sys.exit('usage: mesh_check.py NEW_DIRECTORY [--gltf-texture | --room [--require-allocations]]')
    main(Path(sys.argv[1]).resolve(), gltf='--gltf-texture' in flags, check_room='--room' in flags,
         require_allocations='--require-allocations' in flags)
