"""pickup-direct-v1: freeze all CPU images and mutation checks before opening a device."""
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys

from mesh_check import SESSION, SIZES, compare, digest, display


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


def brdf(n, variance, material, fault=None):
    x, _, z = n
    base, rough, metal, spec = material
    nl, nv = max(0, .6*x+.8*z), max(z, .0001)
    if nl == 0:
        return (0.,)*3
    nh = max(0, min(1, (x+3*z)/math.sqrt(10)))
    if fault == 'fixed-specular':
        spec = 1
    if fault == 'no-filter':
        variance = 0
    floor = .04 if fault == 'wrong-floor' else .08
    a2 = min(1, max(floor**4, rough**(2 if fault == 'wrong-alpha' else 4) + min(.18, variance)))
    d = a2 / (math.pi*(1+(a2-1)*nh**2)**2)
    # Correlated masking-shadowing via Smith lambdas rather than shader visibility.
    def lam(c):
        return (math.sqrt(1+a2*(1/c**2-1))-1)/2
    g = 1/(1+lam(nl)+lam(nv))
    if fault == 'separable':
        g = 1/((1+lam(nl))*(1+lam(nv)))
    def channel(c):
        f0 = (1-metal)*.04*spec + metal*c
        f = f0 + (1-f0)*(1-3/math.sqrt(10))**5
        return 3.5*(nl*c*(1-f)*(1-metal)/math.pi + f*d*g/(4*nv))
    return tuple(map(channel, base))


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
        display_bytes = bytearray(width*h*4)
        for index, (r,g,b,a) in enumerate(struct.iter_unpack('<4e', hdr)):
            y, x = divmod(index, width//2)
            seat, y = divmod(y,h)
            struct.pack_into('4B',display_bytes, 4*(y*width+seat*(width//2)+x), display(b),display(g),display(r),255)
        prefix = root / f'expected-{width}-{tick}'
        prefix.with_suffix('.rgba16f').write_bytes(hdr)
        prefix.with_suffix('.bgra').write_bytes(display_bytes)
        yield width,h,tick,hdr,display_bytes,witnesses


def close(actual, expected):
    return all(math.isfinite(a) and abs(a-e) <= .00015+.005*abs(e) for a,e in zip(actual,expected))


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
        assert f['frame_upload_bytes'] == 192+36*f['instances']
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
    player = Path('target/release/ax-player' + ('.exe' if sys.platform == 'win32' else '')).resolve()
    exporter = player.with_name('ax-export'+player.suffix)
    play, source = root/'play', root/'source'
    play.mkdir()
    shutil.copytree('examples/pickup',source)
    (source/'mesh.json').write_text(json.dumps(mesh))
    path = source/'main.luau'
    entry = path.read_text().split('    draw = function()')[0] + (source/'direct.luau').read_text()
    # Check both post-update rows inside the ordinary Game even when draw is disabled.
    entry = 'local function pickup()\n' + entry + '''
end
local cart = pickup()
local update, n = cart.update, 0
cart.update = function()
    update()
    n += 1
    local s = cart.sample
    assert(s.pickup == 0 and s.x[1] == n - 2 and s.x[2] == 2 - n)
    assert(s.score[1] == n - 1 and s.score[2] == 0)
end
return cart
'''
    for name, script in [('invalid',entry.replace('specular = view.slot - 1','specular = 0/0')), ('game',entry)]:
        path.write_text(script)
        subprocess.run([exporter,'source','build.axrom'],cwd=root,timeout=30,check=True)
        (root/'build.axrom').rename(play/f'{name}.axrom')
    shutil.rmtree(source)
    (play/'session.json').write_text(json.dumps(SESSION))
    (play/'move.json').write_text('{"version":1,"actions":[{"name":"move","kind":"button"}]}')
    (play/'both.bin').write_bytes(b''.join(struct.pack('<QQQ20x',1,p=='P',0) for p in 'PPHH'))
    def run(out, mode, backend='', rom='game', code=0):
        result = subprocess.run([player,mode,rom+'.axrom','--session','session.json','--ticks','2',
                                 '--input-schema','move.json','--inputs','both.bin','--out',out],cwd=play,
                                timeout=45,env=dict(os.environ,WGPU_BACKEND=backend.lower()) if backend else None)
        report = json.loads((play/out/'report.json').read_bytes())
        assert report['exit'] == result.returncode == code, (out,report.get('reason'))
        return report
    invalid = run('invalid','check-texture',rom='invalid',code=4)
    assert invalid['phase'] == 'draw' and invalid['artifacts'] == [] and 'graphics' not in invalid
    # GL is not compiled into the Vulkan/DX12 Player. Never fall back silently.
    missing = run('unavailable','check-texture','gl',code=6)
    assert missing['reason'] == 'adapter' and missing['artifacts'] == []
    binary, rom = digest(player.read_bytes()), digest((play/'game.axrom').read_bytes())
    print('Player',binary,'ROM',rom)
    pixels = frames = 0
    for name, mode, backend in [('run','run',''),('draw','draw','')] + [
            (b+'-'+m,m,b) for b in ('Vulkan','Dx12') for m in ('check-texture','check-window')]:
        report = run(name,mode,backend)
        assert not report['partial'] and report['last_confirmed'] == 1 and report['forward'] == 2
        identity = report['identity']
        assert identity['rom_sha256'] == rom and identity['player_sha256'] == binary
        assert report['result']['tick'] == 1 and report['result']['outcome']['values'] == {'1':1,'2':0}
        trace = (report['result'], *(identity[k] for k in ('inputs_sha256','context_sha256','rules_sha256','mesh')))
        if mode == 'run':
            baseline = trace
        assert trace == baseline
        if backend:
            assert 'standard_mesh' in identity['effective']
            check(play/name, report, cases, backend, mode=='check-window', 24*len(mesh['positions'])+12*len(mesh['triangles']))
            frames += len(report['artifacts'])
            pixels += sum(math.prod(a['frame']['size']) for a in report['artifacts'])
    print('pickup-direct-v1 PASS',frames,'frames',pixels,'pixels per comparison')


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve())
