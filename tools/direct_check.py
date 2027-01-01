"""Check direct lighting, Console captures (--frames) or the Linux job (--linux-headless)."""
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess
import sys

import linux_support
from pickup_support import digest, pickup_source, pickup_trace, release_pair, run_pickup, write_pickup_inputs
from render_support import SIZES, VIEW_BYTES, brdf, close, compare, display_frame


# Only the camera-facing hemisphere is visible. Snap source XY so every projected
# vertex is on the 1/128 pixel grid at both sizes; no edge exclusion band.
def sphere():
    points, normals, faces = [(0., 0., .25)], [(0., 0., 1.)], []
    for ring in range(1, 9):
        t = ring * math.pi / 16
        for i in range(32):
            a = i * math.tau / 32
            x, y, z = math.sin(t)*math.cos(a), math.sin(t)*math.sin(a), math.cos(t)
            normals.append((x, y, z))
            points.append((round(x*1024)/4096, round(y*1024)/4096, z/4))
            k = len(points)-1
            j = k+1 if i < 31 else k-31
            if ring == 1:
                faces.append((0, k, j))
            else:
                faces.extend([(k-32, k, j), (k-32, j, j-32)])
    # Constant normals: zero variance at the mirror peak and near-tangent view.
    for x, n in [(-.125, (1/math.sqrt(10), 0, 3/math.sqrt(10))), (.125, (1, 0, .00001))]:
        k = len(points)
        points.extend([(x-.0625,.3125,0), (x+.0625,.3125,0), (x,.4375,0)])
        normals.extend([n]*3)
        faces.append((k, k+1, k+2))
    # Tilted face: N·L > 0 but N·H < 0. At roughness 1, GGX D must still be 1/π.
    k = len(points)
    length = math.hypot(17, 11)
    points.extend([(-.0625,.3125,.0625), (.0625,.3125,-.0625), (0,.4375,0)])
    normals.extend([(17/length, 0, -11/length)]*3)
    faces.append((k, k+1, k+2))
    return dict(positions=points, normals=normals, triangles=faces)


def samples(mesh, h):
    # Binary64 barycentrics; extrapolate helper lanes in the *same primitive*.
    # All projected centres of instances are even in each dimension.
    result = {}
    for face in mesh['triangles']:
        xy = [(x*h/2, -y*h/2) for x, y, _ in (mesh['positions'][i] for i in face)]
        ns = [mesh['normals'][i] for i in face]
        edges = [(xy[i-2], xy[i-1]) for i in range(3)]
        def weights(x, y):
            return [(x-a)*(d-b) - (y-b)*(c-a) for (a,b),(c,d) in edges]
        def normal(x, y):
            w = weights(x, y)
            v = [sum(a*b for a,b in zip(axis,w)) for axis in zip(*ns)]
            length = math.hypot(*v)
            return tuple(a/length for a in v)
        xs, ys = zip(*xy)
        for j in range(math.floor(min(ys)), math.ceil(max(ys))):
            for i in range(math.floor(min(xs)), math.ceil(max(xs))):
                x, y = i+.5, j+.5
                if any(w < 0 or (w == 0 and not (d > b or (d == b and c < a)))
                       for w, ((a,b),(c,d)) in zip(weights(x,y),edges)):
                    continue
                assert (i,j) not in result
                n = normal(x,y)
                variance = (math.dist(n, normal((i^1)+.5,y))**2 + math.dist(n, normal(x,(j^1)+.5))**2)/2
                result[i,j] = n, variance
    return result


def oracle(mesh, width, h, root):
    tile = samples(mesh, h)
    warm, cool = (.8,.4,.2), (.2,.4,.8)
    # Check mutations in linear light using the same acceptance envelope as the readback.
    rejected = dict.fromkeys(['fixed-specular','no-filter','wrong-floor','wrong-alpha','separable'], 0)
    witnesses = {}
    views = []
    for slot in range(2):
        image = bytearray(struct.pack('<4e', .024,.031,.044,1)*(width//2*h))
        for row, y in enumerate((.5,-.5)):
            for column, x in enumerate((-.875,-.3125,.3125,.875)):
                mat = (warm, column/2, row, slot) if column < 3 else (cool,.25,.5,.5)
                for (i,j), (n,var) in tile.items():
                    px, py = int(width/4+x*h/2)+i, int(h/2-y*h/2)+j
                    offset = 8*(py*(width//2)+px)
                    if column == 3 and row == 1:
                        color = (0.,1.,1.)
                    else:
                        color = brdf(n,var,mat)
                        for fault in rejected:
                            wrong = brdf(n,var,mat,fault)
                            if not close(color, wrong):
                                rejected[fault] += 1
                                gap = math.dist(color,wrong)
                                if fault not in witnesses or gap > witnesses[fault][0]:
                                    witnesses[fault] = gap, slot*len(image)+offset, wrong
                    struct.pack_into('<4e', image, offset, *color, 1)
        views.append(image)
    assert min(rejected.values()) > 10, rejected
    print('failing controls', width, rejected, 'samples per instance', len(tile), flush=True)
    for tick in (0,1):
        if tick:
            for view in views:
                for i,j in tile:
                    px, py = int(width/4-.875*h/2)+i, h//4+j
                    struct.pack_into('<4e', view, 8*(py*(width//2)+px), .024,.031,.044,1)
        hdr = b''.join(views)
        display_bytes = display_frame(root, width, h, tick, hdr)
        yield width,h,tick,hdr,display_bytes,witnesses


def check(folder, receipt, cases, backend, window, mesh_bytes):
    g = receipt['graphics']
    print(folder.name, {k:g[k] for k in ('adapter','backend','driver','driver_info','setup_us','unloaded')})
    assert g['backend'] == backend and g['format'] == 'Bgra8UnormSrgb'
    assert g['hdr'] == 'Rgba16Float' and g['depth'] == 'Depth24Plus' and g['samples'] == 1
    assert not window or g['resize_ack']
    assert g['mesh_uploads'] == 1 and g['mesh_bytes'] == g['upload_charges']['planned_graphics']['live'] == mesh_bytes
    assert all(pool['live'] == 0 for pool in g['unloaded'].values())
    images = []
    for i, (a, case) in enumerate(zip(receipt['artifacts'], cases*(2 if window else 1), strict=True)):
        w,h,tick,expected,bgra,witnesses = case
        f = a['frame']
        assert a['complete'] and f['submission'] == i+1 and f['tick'] == tick and f['size'] == [w,h]
        assert f['presented'] == (window and i < len(cases))
        assert f['mesh_upload'] == (i == 0)
        assert f['instances'] == 16-2*tick and f['standard_draws'] == 14-2*tick
        assert f['views'] == f['indexed_draws'] == 2 and f['bind_groups'] == 4
        assert f['frame_upload_bytes'] == 2*VIEW_BYTES+72*f['instances']
        assert f['hdr']['stride'] == w*4
        hdr, raw = [(folder / item['path']).read_bytes() for item in (f['hdr'],a)]
        for data, item in [(hdr,f['hdr']), (raw,a)]:
            assert digest(data) == item['sha256'] and len(data) == item['bytes']
        bad, worst, peak = 0, 0., 0.
        for p,(actual, ref) in enumerate(zip(struct.iter_unpack('<4e',hdr),struct.iter_unpack('<4e',expected),strict=True)):
            if actual[3] != 1 or not close(actual,ref):
                if not bad:
                    print('first HDR mismatch: index, observed, reference',p,actual,ref)
                bad += 1
            worst = max(worst, *(abs(c-e)/(.00015+.005*e) for c,e in zip(actual,ref)))
            peak = max(peak, *actual)
        error = compare(raw,bgra,w)
        print(i+1, w,tick,'HDR bad, max/tolerance, peak', bad,round(worst,5),peak,'display',error['maximum'],
              'submit/gpu/mesh_ns',f['submit_ns'],f['gpu_ns'],f.get('mesh_pass_ns'),flush=True)
        assert bad == error['bad_channels'] == 0 and peak > 1, error
        if tick == 0:
            for fault, (_,offset,wrong) in witnesses.items():
                assert not close(struct.unpack_from('<3e',hdr,offset),wrong), fault
        if i >= len(cases):
            original, surface = images[i-len(cases)]
            assert hdr == original and not compare(raw,surface,w)['bad_channels']
        images.append((hdr,raw))


def main(root):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    root.mkdir()
    mesh = sphere()
    cases = [case for size in SIZES for case in oracle(mesh,*size,root)]
    console, exporter = release_pair()
    play, source = root/'play', root/'source'
    play.mkdir()
    shutil.copytree('examples/pickup',source)
    (source/'mesh.json').write_text(json.dumps(mesh))
    path = source/'main.luau'
    entry = pickup_source(path, (source/'direct.luau').read_text(), check_steps=True)
    for name, script in [('invalid',entry.replace('specular = view.slot - 1','specular = 0/0')), ('game',entry)]:
        path.write_text(script)
        subprocess.run([exporter,'export','source','build.axrom'],cwd=root,timeout=30,check=True)
        (root/'build.axrom').rename(play/f'{name}.axrom')
    shutil.rmtree(source)
    write_pickup_inputs(play)
    invalid = run_pickup(console, play, mode='check-texture', out='invalid', cart='invalid', code=4)
    assert invalid['phase'] == 'draw' and invalid['artifacts'] == [] and 'graphics' not in invalid
    # GL is not compiled into the Vulkan/DX12 Console. Never fall back silently.
    missing = run_pickup(console, play, mode='check-texture', out='unavailable', backend='gl', code=6)
    assert missing['reason'] == 'adapter' and missing['artifacts'] == []
    binary, rom = digest(console.read_bytes()), digest((play/'game.axrom').read_bytes())
    print('Console',binary,'ROM',rom)
    pixels = frames = 0
    baseline = None
    for name, mode, backend in [('run','run',''),('draw','draw','')] + [
            (b+'-'+m,m,b) for b in ('Vulkan','Dx12') for m in ('check-texture','check-window')]:
        report = run_pickup(console, play, mode=mode, out=name, backend=backend)
        baseline = pickup_trace(report, binary, rom, mode=mode, baseline=baseline)
        if backend:
            assert 'standard_mesh' in report['identity']['effective']
            check(play/name, report, cases, backend, mode=='check-window', 24*len(mesh['positions'])+12*len(mesh['triangles']))
            frames += len(report['artifacts'])
            pixels += sum(math.prod(a['frame']['size']) for a in report['artifacts'])
    print('pickup-direct-v1 PASS',frames,'frames',pixels,'pixels per comparison')


def capture(root, console, exporter, profile='software-vulkan', *, linux=None):
    """Exercise the shipping pair, not the window-only direct-light qualification."""
    import os
    from PIL import Image
    from pickup_support import recording
    from render_support import CLEAR, display

    if not __debug__:
        raise RuntimeError('enable Python assertions')
    evidence = {} if linux is None else linux
    evidence['case'] = 'Frames export'
    root.mkdir()
    source, play = root/'source', root/'play'
    shutil.copytree('examples/pickup', source)
    path = source/'main.luau'
    pickup = path.read_text()
    # #213 control: the leading seat determines the far token at contact.
    assert pickup.count('ax.mesh(0.25, 0, 0, 16711680)') == 1
    path.write_text(pickup.replace('ax.mesh(0.25, 0, 0, 16711680)',
                                   'ax.mesh(0.25, 0, 0, if s.score[2] > 0 then 255 else 16711680)'))
    subprocess.run([exporter, 'export', 'source', 'tokens.axrom'], cwd=root, timeout=30, check=True)
    shutil.rmtree(source)
    # Export the checked-in editable project unchanged, then mutate a second copy.
    project = Path('examples/frames')
    shutil.copytree(project, source)
    mesh = sphere()
    source_mesh = json.loads((source/'mesh.json').read_bytes())
    assert source_mesh.keys() == mesh.keys()
    # Compare the exporter's triples, not platform-specific binary64 trig results.
    for field, fmt in [('positions', '<3f'), ('normals', '<3f'), ('triangles', '<3I')]:
        assert len(source_mesh[field]) == len(mesh[field]), field
        for i, (actual, expected) in enumerate(zip(source_mesh[field], mesh[field])):
            assert struct.pack(fmt, *actual) == struct.pack(fmt, *expected), (field, i)
    # Let the public project test produce the ROM, input stream and both
    # schedules. Keep its replay receipt for comparison after moving the stage.
    subprocess.run([exporter, 'test', 'source', '--scenario', 'late'], cwd=root, timeout=90, check=True)
    stage, = root.glob('ax-test-*')
    stage.rename(play)
    (root/'tokens.axrom').rename(play/'tokens.axrom')
    entry = path.read_text()
    marker = 'ax.mesh(0.5, y, 0, tint)'
    assert entry.count(marker) == 1
    path.write_text(entry.replace(marker, ''))
    subprocess.run([exporter, 'export', 'source', 'build.axrom'], cwd=root, timeout=30, check=True)
    (root/'build.axrom').rename(play/'omit.axrom')
    shutil.rmtree(source)
    assert (play/'inputs-0.bin').read_bytes() == recording([(1, 3), (1, 2), (1, 0), (1, 3)])
    (play/'both.bin').write_bytes(recording([(2, 3), (1, 0), (1, 3)]))
    # Freeze every pixel before opening a device. The projected centres are even,
    # so the same derivative quads and top-left rule apply as in pickup-direct.
    w, h = 324, 256
    tile = samples(mesh, h)
    green, blue = (0, 1, 0), (0, 0, 1)
    frames, expected = [], []
    for tick, (cy, color) in enumerate([(128, green), (64, green), (192, blue), (128, blue), (64, blue)], -1):
        hdr = bytearray(struct.pack('<4e', *CLEAR) * (w*h))
        for (i, j), (n, var) in tile.items():
            lit = brdf(n, var, ((.8, .4, .2), .5, 0, 1))
            for x, y, rgb in [(98, 128, lit), (226, cy, color)]:
                struct.pack_into('<4e', hdr, ((y+j)*w+x+i)*8, *rgb, 1)
        rgba = bytes(c for r,g,b,a in struct.iter_unpack('<4e', hdr) for c in (display(r), display(g), display(b), 255))
        expected.append((hdr, rgba))
        (root/f'expected-{tick}.rgba').write_bytes(rgba)
        frames.append(dict(at='initial' if tick < 0 else f'confirmed:{tick}',
                           pixels=[[226, cy, [*map(display, color), 255], 1]]))
    request = dict(version=1, profile=profile, view='slot:2', size=[w,h], frames=frames,
                   texture='scene', buffer=['indices', 4, 8])
    assert json.loads((project/'frames.json').read_bytes()) == dict(request, profile='software-vulkan')
    env = {k:v for k,v in os.environ.items() if k not in ('DISPLAY', 'WAYLAND_DISPLAY')}
    evidence['devkit'] = digest(exporter.read_bytes())
    evidence['console'] = digest(console.read_bytes())
    print('DevKit', evidence['devkit'], 'Console', evidence['console'],
          'ROM', digest((play/'game.axrom').read_bytes()), flush=True)

    def run(out, code=0, *, spec=request, cart='game', schedule: str | None = 'case-0.json',
            inputs='inputs-0', **variables):
        evidence['case'] = out
        evidence.pop('tick', None)
        args = [console, 'run', cart+'.axrom', '--session', 'session.json', '--ticks', '4',
                '--input-schema', 'schema.json', '--inputs', inputs+'.bin']
        if schedule:
            args += ['--record', schedule]
        if spec:
            (play/(out+'.json')).write_bytes(spec if isinstance(spec, bytes) else json.dumps(spec).encode())
            args += ['--frames', out+'.json']
        folder = play/out
        result = subprocess.run([*args, '--out', out], cwd=play, timeout=90, env=dict(env, **variables))
        r = json.loads((folder/'report.json').read_bytes())
        print(out, result.returncode, r.get('reason'), r.get('first_difference'), flush=True)
        assert r['exit'] == result.returncode == code and r['partial'] == (code > 1), (
            out, code, result.returncode, r.get('reason'), r.get('detail'), r.get('first_difference'))
        assert not list(folder.glob('*.partial'))
        assert {p.name for p in folder.iterdir()} == {'report.json', *(a['path'] for a in r['artifacts'])}
        if code > 1:
            assert not r['artifacts'] and r['result'] is None
            return r
        assert r['forward'] == 4 and r['last_confirmed'] == 3
        for a in r['artifacts']:
            data = (folder/a['path']).read_bytes()
            assert a['complete'] and digest(data) == a['sha256'] and len(data) == a['bytes']
        return r

    cpu = run('cpu', spec=None)
    replay = json.loads((play/'replay-0/report.json').read_bytes())
    assert replay['trace_sha256'] == cpu['trace_sha256'] and replay['result'] == cpu['result']
    assert [cpu[k] for k in ('attempts','restores','max_depth','resimulated','stalls')] == [5,1,2,2,1]
    assert 'graphics' not in cpu and 'capture' not in cpu
    assert [a['role'] for a in cpu['artifacts']] == ['recording']
    assert cpu['identity']['player_sha256'] == evidence['console']
    evidence['cpu'] = dict(trace_sha256=cpu['trace_sha256'], rom_sha256=cpu['identity']['rom_sha256'],
                           last_confirmed=cpu['last_confirmed'], resimulated=cpu['resimulated'])
    # Even with every readback enabled, a large request reaches the actual
    # adapter check. Only the requested raw attachments and PNGs go to disk.
    def rejected(name, manifest, spec):
        driver = dict(VK_DRIVER_FILES=str(manifest), VK_ICD_FILENAMES=str(manifest))
        refusal = run(name, 6, spec=spec, **driver)
        assert refusal['failed_tick'] == -1 and refusal['phase'] == 'presentation'
        assert 'indices' in refusal['detail'] and refusal['capture']['completed'] == 0
        view = spec['frames'][0].get('view', spec['view'])
        assert refusal['capture']['first_missing'] == dict(picture=1, at='initial', view=view)
        assert view in refusal['detail']
        assert refusal['capture']['effective'] == [] and refusal['reason'] == 'adapter'
        assert profile in refusal['detail'] and 'vulkaninfo' in refusal['detail']
        if linux is not None:
            plain = run(name+'-cpu', 0, spec=None, **driver)
            assert 'graphics' not in plain and 'capture' not in plain
            assert plain['trace_sha256'] == cpu['trace_sha256'] and plain['result'] == cpu['result']
            evidence[name] = dict(exit=refusal['exit'], reason=refusal['reason'], detail=refusal['detail'],
                                  trace_sha256=plain['trace_sha256'])
            evidence['case'] = name
        return refusal

    first_view = [dict(frames[0], view='slot:1'), *frames[1:]]
    missing = rejected('missing', play/'absent-icd.json', dict(request, size=[4096,4096], frames=first_view))
    sizes = missing['limits']['frames']
    raw = 4096*4096*8 + 8
    assert sizes['padded_bytes_each'] == 4096*4096*4 + raw
    assert sizes['output_bound'] == len(frames)*(sizes['png_bytes_each'] + raw)
    if linux is not None:
        # A present manifest pointing at a real file which cannot be an ICD.
        wrong = play/'incompatible-icd.json'
        wrong.write_text(json.dumps(dict(file_format_version='1.0.0', ICD=dict(
            api_version='1.1.0', library_path=str(wrong)))))
        rejected('incompatible', wrong, request)

    for i, (invalid, detail) in enumerate([
            (dict(texture='unknown'), 'texture'),
            (dict(buffer=['vertices',4,8]), 'indices'),
            (dict(buffer=['indices',4,3]), 'length 3'),
            (dict(buffer=['indices',65536,4]), 'offset 65536'),
            (dict(buffer=['indices',0,65540]), 'length 65540'),
            (dict(view='slot:3'), 'view'),
            (dict(frames=[dict(at='initial', view='slot:3')]), 'Frame 1'),
            (dict(frames=[frames[0], dict(at='initial', view='slot:1'), frames[0]]),
             'Frame 3 repeats slot:2'),
            (dict(frames=[dict(at='initial', marker='bad\nname')]), 'Frame 1 marker'),
            (dict(frames=[dict(at='confirmed:4')]), '0 to 3'),
            (dict(frames=frames*2), 'Frame 6 must come after frame 5'),
            (dict(buffer=['indices', 2**64 - 4, 8]), 'buffer offset'),
            (dict(size=[0,256]), '0x256'),
            (dict(frames=frames[::-1]), 'Frame 2'),
            (dict(frames=[frames[0]]*2), 'Frame 2'),
            (dict(frames=[dict(at='initial', pixels=[[w,0,[0,0,0,0],0]])]), 'pixel 1'),
            (dict(frames=[dict(at='confirmed:00')]), 'unpadded'),
            (dict(profile='other'), 'profile'),
            (dict(frames=[]), '0 frames'),
            (dict(frames=[dict(at='initial', pixels=[[1,1,[0,0,0,0],0]]*32 +
                                                   [[w,0,[0,0,0,0],0]])]), 'pixel 33')]):
        refusal = run(f'invalid-{i}', 2, spec=dict(request, **invalid))
        assert not refusal['initialized'] and refusal['reason'] == 'invalid_capture'
        assert detail in refusal['detail']
    refusal = run('invalid_json', 2, spec=dict(request, frames=[['initial',[]]]))
    assert not refusal['initialized'] and refusal['reason'] == 'invalid_json'
    # Formatting the same checks must not inflate the receipt or change its pixels.
    full = json.dumps(dict(request, frames=[dict(f, pixels=f['pixels']*32) for f in frames]),
                      indent=4).encode().ljust(256 << 10)
    padded = run('padded', spec=full)
    assert padded['capture']['sha256'] == digest(full)
    assert padded['limits']['frames']['pending_bytes'] == 0
    assert padded['limits']['frames']['report_bound'] <= padded['limits']['report_bytes']
    refusal = run('too_large', 2, spec=full + b' ')
    assert not refusal['initialized'] and refusal['reason'] == 'too_large'
    assert '262145 bytes' in refusal['detail'] and '262144 bytes' in refusal['detail']
    # Capture one disputed pickup through DevKit, including the automatic
    # comparison with on-time delivery. Both sets previously failed admission.
    evidence['case'] = 'Pickup late'
    subprocess.run([exporter, 'copy', 'pickup', 'duel'], cwd=root, check=True, timeout=30)
    sequence = [dict(at=f'confirmed:{t}', pixels=[]) for t in range(171,183)]
    # The first shader fallback belongs to the extra picture, even with a
    # second picture at the same tick and a different default view.
    sequence.insert(8, dict(at='confirmed:179', view='slot:2', marker='Point'))
    duel = root/'duel'
    (duel/'frames.json').write_text(json.dumps(dict(
        version=1, profile=profile, view='spectator', size=[960,540], frames=sequence)))
    # A five-read Screen pass exceeds the frame budget only when submitted.
    # Score frames 179 and 180 fall back, then the last two frames have no pass.
    with (duel/'ax.toml').open('a') as config:
        config.write('\n[shaders.lift]\nfile = "lift.toml"\n')
    reads = ' + '.join(['ax_input(v.uv)'] * 5)
    (duel/'lift.toml').write_text('version = 1\ndomain = "screen"\n'
                                 f'source = "fn screen(v: Screen) -> vec4f {{ return ({reads}) / 5.0; }}"\n')
    main = duel/'main.luau'
    marker = 'local s = view.sample'
    lift = 'if s.score[2] > 0 then ax.shader("lift").screen("hdr") end'
    main.write_text(main.read_text().replace(marker, f'{marker}\n        {lift}'))
    output = subprocess.check_output([exporter, 'test', 'duel', '--scenario', 'late', '--capture'],
                                     cwd=root, env=env, timeout=150)
    assert output.count(b'warning late confirmed:179 slot:2') == 1, output
    assert b'screen hdr shader lift' in output and b'reduce frame operations' in output
    receipt, = root.glob('ax-test-*/case-*/report.json')
    checks = json.loads(receipt.read_bytes())
    assert checks['capture']['completed'] == len(sequence) and checks['resimulated'] > 0
    first = checks['capture']['first_shader_refusal']
    assert first['tick'] == 179 and first['picture'] == 9 and first['shader'] == 'lift'
    assert first['limit']['requested'] > first['limit']['allowed']
    assert 'screen' not in checks['graphics']['last_frame']
    evidence['pickup_late'] = checks['capture']['completed']
    sizes = checks['limits']['frames']
    assert sizes['output_bound'] == len(sequence)*sizes['png_bytes_each']
    # The default camera spans two metres vertically. At x=±.25 the centres
    # project to x=137.5 and 182.5. CPU rectangle commands are not visible.
    def pixel(x, rgb):
        return [x, 90, [*map(display, rgb), 255], 1]
    tokens = dict(version=1, profile=profile, view='slot:2', size=[320,180], frames=[
        dict(at='confirmed:0', pixels=[pixel(137, green)]),
        dict(at='confirmed:1', pixels=[pixel(137, CLEAR[:3]), pixel(182, blue)]),
        dict(at='confirmed:3', pixels=[pixel(137, green), pixel(182, blue)])])
    for name, status, changes, opts in [
            ('tokens', 0, {}, {}), ('on-time', 0, {}, dict(schedule='straight-0.json')),
            ('wrong-seat', 1, dict(view='slot:1'), {}),
            ('wrong-winner', 1, {}, dict(schedule=None, inputs='both'))]:
        r = run(name, status, cart='tokens', spec=dict(tokens, **changes), **opts)
        if status:
            assert r['failed_tick'] == (0 if name == 'wrong-seat' else 1)
        else:
            assert r['trace_sha256'] == cpu['trace_sha256']
            assert [a['tick'] for a in r['artifacts'] if a['role']=='frame'] == [0,1,3]
    # No recording required. Use exactly the last four bytes of the first index buffer.
    last = len(mesh['triangles'])*12 - 4
    solo = dict(request, view='spectator', frames=[dict(at='confirmed:1')], buffer=['indices',last,4])
    del solo['texture']
    r = run('solo', spec=solo, schedule=None)
    index, frame = r['artifacts']
    assert index['role'] == 'indices' and index['offset'] == last and index['length'] == 4
    assert (play/'solo'/index['path']).read_bytes() == struct.pack('<I', mesh['triangles'][-1][-1])
    assert frame['view'] == 'spectator' and frame['tick'] == 1 and frame['role'] == 'frame'
    assert r['result'] == cpu['result']
    # A second launch cannot replace a completed receipt, even with the same inputs.
    before = (play/'solo/report.json').read_bytes()
    collision = subprocess.run([console, 'run', 'game.axrom', '--session', 'session.json', '--ticks', '4',
                                '--neutral', '--frames', 'solo.json', '--out', 'solo'], cwd=play, env=env, timeout=30)
    assert collision.returncode == 5 and (play/'solo/report.json').read_bytes() == before
    # Earlier watches and earlier pixel assertions each win over a later difference.
    wrong = json.loads((play/'case-0.json').read_bytes())
    wrong['checks'][0][1][0] = 123
    (play/'bad-plan').write_text(json.dumps(wrong))
    for name, selected, tick in [('watch-first', frames[2:], 0), ('picture-first', frames, -1)]:
        r = run(name, 1, cart='omit', schedule='bad-plan', spec=dict(request, frames=selected))
        assert r['failed_tick'] == tick and r['first_difference']['tick'] == tick
        assert r['reason'] == ('trace_mismatch' if tick == 0 else 'pixel_mismatch')
    failures = []
    for name in ('corrected', 'repeat', 'control', 'omit'):
        r = run(name, int(name == 'omit'), schedule='straight-0.json' if name == 'control' else 'case-0.json',
                cart='omit' if name == 'omit' else 'game')
        assert r['trace_sha256'] == cpu['trace_sha256'] and r['result'] == cpu['result']
        receipt = r['capture']
        assert receipt['sha256'] == digest((play/(name+'.json')).read_bytes())
        assert receipt['completed'] == len(frames) and receipt['required'] == receipt['effective']
        assert receipt['required'] == [profile,'rgba8-srgb','scene','indices','standard_mesh']
        assert len(r['artifacts']) == 3*len(frames)+1
        if name in ('corrected', 'repeat'):
            assert (play/name/'run.axr').read_bytes() == (play/'cpu/run.axr').read_bytes()
        if name == 'corrected':
            # Replay the CPU recording made above. The DevKit case also embeds an expectation.
            evidence['case'] = 'stills'
            shutil.copyfile(play/'cpu/run.axr', play/'cpu.axr')
            subprocess.run([console, 'run', 'game.axrom', '--replay', 'cpu.axr',
                            '--frames', 'corrected.json', '--out', 'stills'],
                           cwd=play, env=env, timeout=90, check=True)
            stills = json.loads((play/'stills/report.json').read_bytes())
            assert stills['replay_sha256'] == digest((play/'cpu.axr').read_bytes())
            for field in ('identity', 'trace_sha256', 'result', 'capture'):
                assert stills[field] == r[field], field
            assert stills['artifacts'] == [a for a in r['artifacts'] if a['role'] != 'recording']
            for item in stills['artifacts']:
                assert digest((play/'stills'/item['path']).read_bytes()) == item['sha256']
            evidence['case'] = name
        g = r['graphics']
        if linux is not None:
            adapter = {k: g[k] for k in ('backend','device_type','adapter','driver','driver_info')}
            assert evidence.setdefault('adapter', adapter) == adapter, adapter
        assert g['backend'] == 'Vulkan' and g['samples'] == 1
        assert all(pool['live'] == 0 for pool in g['unloaded'].values())
        assert (g['format'], g['hdr'], g['depth']) == ('Bgra8UnormSrgb','Rgba16Float','Depth24Plus')
        if profile == 'software-vulkan':
            assert g['device_type'] == 'Cpu'
        print(name, g['adapter'], g['driver'], g['driver_info'])
        folder = play/name
        if name == 'omit':
            assert r['failed_tick'] == -1 and r['first_difference']['view'] == 'slot:2'
            evidence['omit'] = r['first_difference']
        elif name == 'corrected' and linux is not None:
            fields = ('role','view','canvas','tick','at','format','size','stride','offset','length','path')
            evidence['images'] = [{k: a[k] for k in fields if k in a}
                                  for a in r['artifacts'] if a['role'] != 'recording']
            evidence['png_sha256'] = [a['sha256'] for a in r['artifacts'] if a['role'] == 'frame']
        for tick, (hdr, rgba) in enumerate(expected, -1):
            evidence['tick'] = tick
            def artifact(role):
                item, = [a for a in r['artifacts'] if a['role'] == role and a['tick'] == tick]
                return item, folder/item['path']
            buf, indices = artifact('indices')
            assert (buf['format'],buf['offset'],buf['length']) == ('u32le',4,8)
            assert indices.read_bytes() == struct.pack('<II', 1, 2)
            tex, linear = artifact('scene')
            assert tex['stride'] == 2816 and tex['size'] == [w,h] and tex['format'] == 'Rgba16Float'
            data = linear.read_bytes()
            assert len(data) == h*tex['stride']
            actual = b''.join(data[y*2816:y*2816+w*8] for y in range(h))
            bad = sum(a[3] != 1 or not close(a,b) for a,b in zip(struct.iter_unpack('<4e',actual),
                                                               struct.iter_unpack('<4e',hdr), strict=True))
            frame, png = artifact('frame')
            assert frame['view'] == 'slot:2' and frame['stride'] == 1536
            assert frame['camera'] == [0,0,4,0,0,0,-2,0,8] and frame['coverage'] == [0,0,w,h]
            assert frame['canvas'] == dict(logical=None, origin=[0,0], step=2, denominator=2)
            assert frame['at'] == frames[tick+1]['at'] and frame['format'] == 'rgba8-srgb'
            with Image.open(png) as im:
                assert im.format == 'PNG' and im.mode == 'RGBA' and im.size == (w,h)
                raw = im.tobytes()
            error = compare(raw, rgba, w)
            print(name, tick, frame['sha256'], bad, error)
            if bad or error['bad_channels']:
                (root/f'{name}-delta-{tick}.rgba').write_bytes(bytes(abs(a-b) for a,b in zip(raw, rgba)))
            if not (bool(bad) == bool(error['bad_channels']) == (name == 'omit')):
                failures.append((name, tick, bad, error['bad_channels']))
                if linux is not None:
                    raise AssertionError((name, tick, bad, error))
            if linux is not None and name in ('repeat', 'control'):
                assert frame['sha256'] == evidence['png_sha256'][tick+1], (name, tick, frame['sha256'])
    for name, opts in [('other', dict(spec=dict(request, view='slot:1'))),
                       ('both', dict(inputs='both', schedule=None))]:
        r = run(name, 1, **opts)
        assert r['failed_tick'] == (-1 if name == 'other' else 1)
    # Use the moved replay alone to group views before play and after a
    # correction. Compare each file with the corresponding single-view run.
    evidence['case'] = 'marked views'
    group = [dict(at=f['at'], marker='Point', **override)
             for f in (frames[0], frames[2]) for override in ({}, {'view': 'slot:1'})]
    (play/'group.json').write_text(json.dumps(dict(request, frames=group)))
    subprocess.run([console, 'run', 'game.axrom', '--replay', 'cpu.axr',
                    '--frames', 'group.json', '--out', 'group'],
                   cwd=play, env=env, timeout=90, check=True)
    folder = play/'group'
    grouped = json.loads((folder/'report.json').read_bytes())
    assert grouped['capture']['completed'] == len(group) and not grouped['partial']
    assert 'first_missing' not in grouped['capture']
    assert grouped['replay_sha256'] == digest((play/'cpu.axr').read_bytes())
    assert grouped['identity'] == cpu['identity'] and grouped['trace_sha256'] == cpu['trace_sha256']
    assert len(grouped['artifacts']) == 3 * len(group)
    for i, (tick, name) in enumerate([(-1,'corrected'), (-1,'other'), (1,'corrected'), (1,'other')], 1):
        view = 'slot:2' if name == 'corrected' else 'slot:1'
        for ext in ('png', 'indices', 'rgba16f'):
            path = f'frame-{i}.{ext}'
            item, = [a for a in grouped['artifacts'] if a['path'] == path]
            assert item['tick'] == tick and item['view'] == view and item['marker'] == 'Point'
            data = (folder/path).read_bytes()
            assert item['complete'] and digest(data) == item['sha256']
            assert data == (play/name/f'frame-{tick+2}.{ext}').read_bytes()
    assert (folder/'frame-1.png').read_bytes() != (folder/'frame-2.png').read_bytes()
    assert not failures, failures
    del evidence['case']
    print('pickup-frames PASS')


if __name__ == '__main__':
    if sys.argv[1] == '--frames':
        capture(Path(sys.argv[2]).resolve(), *release_pair())
    elif sys.argv[1] == '--linux-headless':
        linux_support.check(Path(sys.argv[2]), capture)
    else:
        main(Path(sys.argv[1]).resolve())
