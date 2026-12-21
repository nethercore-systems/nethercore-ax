"""Independent display and lighting references for pickup captures."""
import math
import struct
import zlib

from pickup_support import digest

SIZES = [(640, 256), (768, 320)]
VIEW_BYTES = 96 + 16 + 4*32 + 32  # Camera and mode, ambient/count, four directionals, sky.


def chunk(tag, data):
    return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag+data))


def png(pixels, size=(2, 2), *, rgb=False, filtered=None):
    header = struct.pack('>2I5B', *size, 8, 2 if rgb else 6, 0, 0, 0)
    rows = filtered or b''.join(b'\0'+bytes(pixels[i]+pixels[i+1]) for i in (0, 2))
    stream = zlib.compress(rows)
    chunks = chunk(b'IDAT', stream) if not rgb else b''.join(chunk(b'IDAT', bytes([x])) for x in stream)
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR', header)+chunks+chunk(b'IEND', b'')


def display(linear):
    half = struct.unpack('<e', struct.pack('<e', linear))[0]
    value = half / (1 + half)
    return round(255 * (12.92 * value if value <= .0031308 else 1.055 * value ** (1 / 2.4) - .055))


def compare(actual, expected, width):
    assert len(actual) == len(expected)
    # One display code for sRGB conversion/half rounding, exact alpha. No mask.
    errors = bytes(abs(a-b) for a, b in zip(actual, expected))
    worst = max(errors)
    i = errors.index(worst)
    bad = sum(e > (0 if j % 4 == 3 else 1) for j, e in enumerate(errors))
    return dict(bad_channels=bad, maximum=worst, xy_channel=[i//4 % width, i//4//width, i%4],
                observed=actual[i], expected=expected[i])


def brdf(n, variance, material, fault=None, *, toward=(3,0,4), radiance=(3.5,)*3):
    base, rough, metal, spec = material
    light = tuple(x/math.hypot(*toward) for x in toward)
    nl, nv = max(0, sum(x*y for x,y in zip(n, light))), max(n[2], .0001)
    if nl == 0:
        return (0.,)*3
    half = (light[0], light[1], light[2] + 1)
    nh = max(0, min(1, sum(x*y for x,y in zip(n, half))/math.hypot(*half)))
    vh = half[2]/math.hypot(*half)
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
    def channel(c, power):
        f0 = (1-metal)*.04*spec + metal*c
        f = f0 + (1-f0)*(1-vh)**5
        return power*(nl*c*(1-f)*(1-metal)/math.pi + f*d*g/(4*nv))
    return tuple(map(channel, base, radiance))


def close(actual, expected):
    return all(math.isfinite(a) and abs(a-e) <= .00015+.005*abs(e) for a,e in zip(actual,expected))


CLEAR = (.024, .031, .044, 1)
TINT = (.8, .5, .25, .625)
WHITE = (255, 255, 255, 255)
FLAT = (128, 128, 255, 255)
BASE = [(8, 128, 220, 153), (232, 96, 64, 240), (120, 210, 56, 128), (160, 64, 230, 192)]
NORMAL = (184, 192, 224, 255)
ORM = (48, 144, 96, 17)
EMISSIVE = (36, 202, 104, 23)
LAYERS = [[WHITE]*4, [FLAT]*4, BASE, [NORMAL]*4] + [
    [tuple(v if i == j else 255 for i, v in enumerate(ORM))]*4 for j in range(3)
] + [[EMISSIVE]*4, [ORM]*4]


def mesh():
    # Split the seam. U increases to the right on the left half, to the left on the right.
    p, uv, tangent, faces = [], [], [], []
    for x, t in [(-.125, 1), (0, -1)]:
        k = len(p)
        for i, j in [(0, 0), (1, 0), (1, 1), (0, 1)]:
            p.append((x+i/8, j/4-.125, 0))
            uv.append((i-1 if t == 1 else -i, -j))
            tangent.append((t, 0, 0, -t))
        faces.extend([(k,k+1,k+2), (k,k+2,k+3)])
    return dict(positions=p, triangles=faces, normals=[(0,.6,.8)]*8,
                surface=dict(uv=uv, tangents=tangent, colors=[TINT]*8, images=dict(size=[2,2], layers=LAYERS)))


def linear(c):
    return c/12.92 if c <= .04045 else ((c+.055)/1.055)**2.4


def display_frame(root, w, h, tick, hdr):
    span = w//2
    bgra = bytearray(w*h*4)
    for i,(r,g,b,_) in enumerate(struct.iter_unpack('<4e',hdr)):
        seat, pos = divmod(i,span*h)
        y,x = divmod(pos,span)
        struct.pack_into('4B',bgra,4*(y*w+seat*span+x),display(b),display(g),display(r),255)
    name = root/f'expected-{w}-{tick}'
    name.with_suffix('.rgba16f').write_bytes(hdr)
    name.with_suffix('.bgra').write_bytes(bgra)
    return bgra


def verify(folder, report, cases, backend, window, mapped, *, imported=False, animated=False, transformed=False):
    g = report['graphics']
    print(folder.name, {k:g[k] for k in ('adapter','backend','driver','driver_info','mesh_bytes','image_bytes','image_staging','upload_charges','unloaded')})
    assert g['backend'] == backend and g['format'] == 'Bgra8UnormSrgb'
    assert g['hdr'] == 'Rgba16Float' and g['depth'] == 'Depth24Plus' and g['samples'] == 1
    assert not window or g['resize_ack']
    assert g['mesh_uploads'] == 1 and g['mesh_bytes'] == 8*(96 if animated else 64)+12*4
    layers = 4 if imported else 9 if mapped else 0
    assert g['image_bytes'] == layers*16 and g['image_staging'] == layers*2*256
    uniform = 288 if transformed else 0
    assert g.get('material_bytes',0) == uniform
    assert g['upload_charges']['planned_graphics']['live'] == g['mesh_bytes']+g['image_bytes']+uniform
    assert g['upload_charges']['temporary']['live'] >= g['mesh_bytes']+g['image_staging']+uniform
    assert all(p['live'] == 0 for p in g['unloaded'].values())
    images = []
    for i,(item,case) in enumerate(zip(report['artifacts'], cases*(2 if window else 1),strict=True)):
        w,h,tick,hdr,bgra,witnesses,histogram = case
        f = item['frame']
        assert f['size'] == [w,h] and f['tick'] == tick and f['submission'] == i+1 and item['complete']
        assert f['presented'] == (window and i < len(cases)) and f['mesh_upload'] == (i == 0)
        assert f['draws_by_map_count'] == histogram and f['standard_draws'] == sum(histogram)
        assert f['palette_bytes'] == (256 if animated else 0)
        assert f['instances'] == (2 if imported else 62 if mapped else 12)
        assert f['frame_upload_bytes'] == 2*VIEW_BYTES+120*f['instances']+f['palette_bytes']
        # Each view instances all solid tiles and all coplanar layers. Only
        # the overlapping red and blue planes need separate depths.
        indexed = 2 if imported else 8 if mapped else 4
        blended = 13+tick if mapped and not imported else 1
        assert f['views'] == f['mesh_passes'] == f['view_uploads'] == 2
        assert f['blended_instances'] == [blended, blended]
        # Each view creates a solid group and a blit group. The additional
        # depth-sorted swatches all share one blended group in that view.
        assert f['mesh_batches'] == f['indexed_draws'] == indexed
        assert f['instance_buffers'] == 4
        assert f['palette_buffers'] == (2 if animated else 0)
        assert f['bind_groups'] == (4 if imported else 6)
        assert f['pipeline_binds'] == (2 if imported else 4) and f['hdr']['stride'] == w*4
        data,raw = [(folder / a['path']).read_bytes() for a in (f['hdr'],item)]
        for buf,meta in [(data,f['hdr']),(raw,item)]:
            assert len(buf) == meta['bytes'] and digest(buf) == meta['sha256']
        bad = covered = 0
        clear = struct.unpack_from('<4e',data)
        worst = 0
        for p,(actual,ref) in enumerate(zip(struct.iter_unpack('<4e',data),struct.iter_unpack('<4e',hdr),strict=True)):
            covered += actual != clear
            if not close(actual,ref) or (ref[3] == 1 and actual[3] != 1):
                if not bad:
                    print('first mismatch',p,actual,ref)
                bad += 1
            worst = max(worst, *(abs(c-e)/(.00015+.005*e) for c,e in zip(actual,ref)))
        error = compare(raw,bgra,w)
        # Each mapped view has a discarded tile and four draws sharing one tile.
        visible = f['instances'] - (8 if mapped and not imported else 0)
        assert covered == visible*(h//8)**2
        slots = (covered//visible)*sum(n*draws for n,draws in enumerate(f['draws_by_map_count']))
        print(i+1,w,tick,'covered/assigned slots, HDR bad/max ratio, display max, submit/gpu ns',covered,slots,bad,round(worst,5),error['maximum'],f['submit_ns'],f['gpu_ns'],flush=True)
        assert bad == error['bad_channels'] == 0, error
        for fault,(_,offset,wrong) in witnesses.items():
            assert not close(struct.unpack_from('<4e',data,offset),wrong), fault
        if i >= len(cases):
            original,surface = images[i-len(cases)]
            assert data == original and not compare(raw,surface,w)['bad_channels']
        images.append((data,raw))
    return images
