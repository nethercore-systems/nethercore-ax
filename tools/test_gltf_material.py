"""Portable pickup import. CPU qualification in CI; explicit Player capture only."""
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

from direct_check import brdf, close
from material_check import BASE, CLEAR, NORMAL, display_frame, linear, mesh, verify
from mesh_check import SIZES, digest, pack_pickup, pickup_trace, run_pickup, write_pickup_inputs

PICKUP = Path('examples/pickup')
SUFFIX = '.exe' if sys.platform == 'win32' else ''
ROM = 'ede54da0d38fb182c2d4fe834266f31eed0374862bf1b1a0f003e5f54ecba43a'
MR = [(15, 144, 96, 13), (31, 168, 77, 17), (39, 108, 177, 51), (56, 199, 48, 77)]
AO = [(48, 97, 55, 11), (99, 31, 66, 12), (172, 88, 44, 13), (224, 64, 92, 14)]
EMIT = [(*c[:3], 37) for c in BASE[:2]] + [(0, 0, 0, 255)]*2
DRAW = '''    draw = function()
        ax.mesh(0, 0, 0, {base_map=1, orme=2, normal=3, roughness=1, metallic=1, emission=1})
    end,
}
'''


def png(pixels, size=(2, 2), *, rgb=False, filtered=None):
    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag+data))
    header = struct.pack('>2I5B', *size, 8, 2 if rgb else 6, 0, 0, 0)
    rows = filtered or b''.join(b'\0'+bytes(pixels[i]+pixels[i+1]) for i in (0, 2))
    stream = zlib.compress(rows)
    chunks = chunk(b'IDAT', stream) if not rgb else chunk(b'IDAT', stream[:3])+chunk(b'IDAT', stream[3:])
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR', header)+chunks+chunk(b'IEND', b'')


def project(source, packed, edited=False, *, green=None):
    source.mkdir()
    name = 'mesh.glb' if packed else 'mesh.gltf'
    (source/'ax.toml').write_text(f'mesh_source="{name}"\n'+(PICKUP/'ax.toml').read_text(), newline='\n')
    (source/'main.luau').write_text((PICKUP/'main.luau').read_text().split('    draw = function()')[0]+DRAW, newline='\n')
    data, views, accessors, images = bytearray(), [], [], []

    def view(blob):
        data.extend(bytes(-len(data) % 4))
        views.append(dict(buffer=0, byteOffset=len(data), byteLength=len(blob)))
        data.extend(blob)
        return len(views)-1

    m = mesh()
    for kind, rows in [('VEC3', [(x*2-1,y,z) for x,y,z in m['positions']]), ('VEC3', m['normals']),
                       ('VEC2', m['surface']['uv']), ('VEC4', m['surface']['tangents'])]:
        index = view(b''.join(struct.pack('<'+len(row)*'f', *row) for row in rows))
        accessors.append(dict(bufferView=index, componentType=5126, count=len(rows), type=kind))
    accessors[0].update(min=[-1.25,-.125,0], max=[-.75,.125,0])
    accessors.append(dict(bufferView=view(bytes(sum(m['triangles'], ()))), componentType=5121, count=12, type='SCALAR'))
    base = BASE.copy()
    if edited:
        base[2] = (214, 37, 83, 128)
    emission, factor = EMIT, [1,1,1]
    if green is not None:
        code, scale = green
        base[0] = (0,0,0,153)
        emission = [(0,code,0,255)] + [(0,0,0,255)]*3
        factor = [0,scale,0]
    for i, pixels in enumerate([base, MR, [NORMAL]*4, AO, emission]):
        blob = png(pixels)
        if packed:
            images.append(dict(bufferView=view(blob), mimeType='image/png'))
        else:
            uri = f'image{i}.png'
            images.append(dict(uri=uri))
            (source/uri).write_bytes(blob)
    primitive = dict(attributes=dict(POSITION=0, NORMAL=1, TEXCOORD_0=2, TANGENT=3), indices=4, material=0)
    pbr = dict(baseColorTexture=dict(index=0), metallicRoughnessTexture=dict(index=1))
    material = dict(pbrMetallicRoughness=pbr, alphaMode='BLEND', normalTexture=dict(index=2),
                    occlusionTexture=dict(index=3), emissiveTexture=dict(index=4), emissiveFactor=factor)
    doc = dict(asset=dict(version='2.0'), scenes=[dict(nodes=[0])], nodes=[dict(translation=[.5,0,0], children=[1]),
               dict(mesh=0, scale=[.5,1,1])], meshes=[dict(primitives=[primitive])], accessors=accessors,
               buffers=[dict(uri='mesh.bin', byteLength=len(data))], bufferViews=views, images=images,
               textures=[dict(sampler=0, source=i) for i in range(5)], samplers=[dict(minFilter=9728, magFilter=9728)],
               materials=[material])
    (source/'mesh.bin').write_bytes(data)
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    if packed:
        pack_pickup(source, len(data))
    if isinstance(factor[1], str):
        # Insert the numeric token after both serializers, keeping GLB lengths intact.
        path = source/name
        blob = path.read_bytes()
        quoted = json.dumps(factor[1]).encode()
        assert blob.count(quoted) == 1
        path.write_bytes(blob.replace(quoted, b' '+quoted[1:-1]+b' '))
    return doc


def export(exe, source, out, error=None):
    r = subprocess.run([exe, source, out], capture_output=True, text=True, timeout=30)
    if error:
        assert r.returncode == 1 and error in r.stderr, (error, r.stderr)
    else:
        assert r.returncode == 0, r.stderr
        original = sum(p.stat().st_size for p in source.iterdir() if p.suffix in ('.png','.bin','.glb','.gltf'))
        assert f'original={original} compiled=663' in r.stdout and 'resident=663 planned_gpu=608' in r.stdout, r.stdout
        print(r.stdout.splitlines()[2], digest(out.read_bytes()))
    return out.read_bytes()


def decoded(rom, edited=False):
    # Independent v5 wire landmarks, not the exporter's unpacker.
    manifest, script = struct.unpack_from('<II', rom, 8)
    record = rom[20+manifest+script:]
    assert digest(record[:-32]) == record[-32:].hex()
    assert struct.unpack_from('<HBBII6f', record) == (5,4,27,8,12,-.125,-.125,0,.125,.125,0)
    assert record[36:43] == b'\x06pickup'
    assert struct.unpack_from('<4f', record, 47) == (-1,0,-1,0)
    body = zlib.decompress(record[63:-32])
    assert len(body) == struct.unpack_from('<I', record, 43)[0] == 300
    m = mesh()
    for i in range(8):
        x,y,z,nx,ny,u,v,tx,ty,sign = struct.unpack_from('<3H2h2H2hB', body, i*27)
        assert math.dist((x/65535*.25-.125,y/65535*.25-.125,z), m['positions'][i]) <= .00005
        assert (u/65535-1,v/65535-1) == m['surface']['uv'][i]
        assert nx == ty == 0 and abs(ny/32767-3/7) < 1/32767
        assert (tx,sign) == ((32767,1) if i<4 else (-32767,0))
    assert struct.unpack_from('<12H3I', body, 216) == sum(m['triangles'], ())+(2,2,3)
    layers = list(struct.iter_unpack('4B', body[252:]))
    base = BASE.copy()
    if edited:
        base[2] = (214,37,83,128)
    assert layers == base + [(48,144,96,255),(99,168,77,255),(172,108,177,0),(224,199,48,0)] + [NORMAL]*4


class MaterialImport(unittest.TestCase):
    def test_emission_underflow(self):
        exe = Path('target/debug/ax-export'+SUFFIX).resolve()
        for packed in (False, True):
            with self.subTest(packed=packed), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                out = root/'game.axrom'
                project(root/'zero', packed, green=(1,0))
                zero = export(exe, root/'zero', out)
                project(root/'black', packed, green=(0,1e-323))
                self.assertEqual(export(exe, root/'black', out), zero)
                for token in ('0e-400', '-0.00E+23', '0.000e-324'):
                    project(root/token, packed, green=(1,token))
                    self.assertEqual(export(exe, root/token, out), zero)
                project(root/'good', packed)
                good = export(exe, root/'good', out)
                self.assertNotEqual(good, zero)
                name = 'mesh.glb' if packed else 'mesh.gltf'
                error = f'{name}: material 0: unrepresentable emission at texel 0'
                for green in [(255,1e-323), (1,1e-310), (1,1e-323), (1,'5e-324'), (1,'1e0')]:
                    source = root/str(green)
                    project(source, packed, green=green)
                    self.assertEqual(export(exe, source, out, error), good)
                for token in ('2.4703282292062328e-324', '1e-400', '-1e-400', '-5e-324', '1.00001'):
                    with self.subTest(token=token):
                        project(root/token, packed, green=(1,token))
                        self.assertEqual(export(exe, root/token, out, f'{name}: material 0: emissiveFactor'), good)
                self.assertEqual(export(exe, root/'good', out), good)

    def test_portable(self):
        exe = Path('target/debug/ax-export'+SUFFIX).resolve()
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            out = root/'game.axrom'
            for packed in (False, True):
                source = root/str(packed)
                project(source, packed)
                rom = export(exe, source, out)
                self.assertEqual(rom, export(exe, source, out))
                if not packed:
                    reference = rom
                self.assertEqual(rom, reference)
                self.assertEqual(digest(rom), ROM)
                decoded(rom)
                if packed:
                    asset = source/'mesh.glb'
                    data = asset.read_bytes()
                    bad = bytearray(data)
                    bad[bad.index(b'IDAT')+4] ^= 1
                    asset.write_bytes(bad)
                    self.assertEqual(export(exe, source, out, 'PNG CRC'), rom)
                    asset.write_bytes(data)
                else:
                    self.refusals(exe, source, out, rom)
                self.assertEqual(export(exe, source, out), rom)

    def refusals(self, exe, source, out, rom):
        def reject(reason):
            self.assertEqual(export(exe, source, out, reason), rom)
        asset = source/'mesh.gltf'
        original = asset.read_bytes()
        # Same normal map as RGB with split IDAT and all four predictive filters.
        normal = source/'image2.png'
        saved = normal.read_bytes()
        c = bytes(NORMAL[:3])
        for rows in (b'\1'+c+bytes(3)+b'\2'+bytes(6), b'\3'+c+bytes([92,96,112])+b'\4'+bytes(6)):
            normal.write_bytes(png(None, rgb=True, filtered=rows))
            self.assertEqual(export(exe, source, out), rom)
        normal.write_bytes(saved)
        doc = json.loads(original)
        doc['materials'][0]['emissiveFactor'] = [112/255]*3
        asset.write_bytes(json.dumps(doc).encode())
        scaled = export(exe, source, out)
        manifest, script = struct.unpack_from('<II', scaled, 8)
        body = zlib.decompress(scaled[20+manifest+script+63:-32])
        self.assertEqual(body[-29:-16:4], bytes([112,112,0,0]))
        self.assertEqual(body[-45:-32:4], bytes([153,240,128,192]))
        asset.write_bytes(original)
        self.assertEqual(export(exe, source, out), rom)
        for reason, mutate in [
            ('EXT_missing', lambda d: d.update(extensionsRequired=['EXT_missing'])),
            ('one primitive', lambda d: d['meshes'][0]['primitives'].append(d['meshes'][0]['primitives'][0])),
            ('incompatible UVs', lambda d: d['materials'][0]['occlusionTexture'].update(texCoord=1)),
            ('sampler', lambda d: d['samplers'][0].update(wrapT=33071)),
            ('sampler', lambda d: d['samplers'][0].update(minFilter=9729)),
            ('transforms', lambda d: d.update(extensionsUsed=['KHR_texture_transform'])),
            ('image URI', lambda d: d['images'][0].update(uri='../image0.png')),
            ('image URI', lambda d: d['images'][0].update(uri='%2e%2e/image0.png')),
            ('image reference', lambda d: d['textures'][2].update(source=99)),
            ('unrepresentable emission', lambda d: d['materials'][0].update(emissiveFactor=[.5]*3)),
            ('vertex order', lambda d: d['accessors'][2].update(count=2**64-1)),
            ('distinct', lambda d: d['meshes'][0]['primitives'][0]['attributes'].update(NORMAL=0)),
        ]:
            doc = json.loads(original)
            mutate(doc)
            asset.write_bytes(json.dumps(doc).encode())
            reject(reason)
        asset.write_bytes(original)
        for i, blob, reason in [
            (3, png(AO, (1,4)), 'grids'), (0, png(BASE, (2**32-1,2**32-1)), 'oversized'),
            (0, png(BASE, (1,1)), 'zlib'), (0, png(BASE)[:-1], 'truncated'),
            (0, png(None, filtered=b'\5'+bytes(17)), 'row filter'),
            (0, png(BASE)+b'junk', 'IEND'),
            (4, png(list(reversed(EMIT))), 'unrepresentable emission'),
            (0, png([(0,0,0,0)] + BASE[1:]), 'unrepresentable emission'),
        ]:
            path = source/f'image{i}.png'
            valid = path.read_bytes()
            path.write_bytes(blob)
            reject(reason)
            path.write_bytes(valid)
        path = source/'image4.png'
        outside = path.rename(source.parent/'image4.png')
        reject('image4.png')
        if sys.platform != 'win32':
            path.symlink_to(outside)
            reject('not a link')
            path.unlink()
            print('symlink refused')
        remaining = (16<<20) - sum(p.stat().st_size for p in source.iterdir() if p.suffix in ('.png','.bin'))
        with path.open('wb') as f:
            f.truncate(remaining)
        reject('PNG signature')
        with path.open('ab') as f:
            f.write(b'x')
        reject('binary allowance')
        outside.replace(path)


def shade(i, side, edited, fault=''):
    # Evaluate source RGB emission directly, without consulting the ORME conversion.
    rgba = (214,37,83,128) if edited and i == 2 else BASE[i]
    base = [linear(c/255) for c in rgba[:3]]
    alpha = rgba[3]/255
    x,y,z = (2*c/255-1 for c in NORMAL[:3])
    if fault == 'invert-y':
        y = -y
    if fault == 'invert-x':
        x = -x
    length = math.hypot(x,y,z)
    n = (side*x/length, (.6*z-.8*y)/length, (.8*z+.6*y)/length)
    rough, metal = MR[i][1]/255, MR[i][2]/255
    if fault == 'swap-gb':
        rough, metal = metal, rough
    if fault == 'ao-as-roughness':
        rough = AO[i][0]/255
    direct = brdf(n, 0, (base,rough,metal,1))
    emission = [linear(c/255) for c in EMIT[i][:3]]
    if fault == 'drop-emission':
        emission = [0]*3
    if fault == 'opacity-as-mask':
        emission = [c*alpha for c in base]
    if fault == 'ignore-opacity':
        alpha = 1
    return tuple((d+e)*alpha+c*(1-alpha) for d,e,c in zip(direct,emission,CLEAR))+(alpha,)


def oracle(root, w, h, edited):
    span, tile = w//2, h//8
    hdr = bytearray(struct.pack('<4e', *CLEAR)*(w*h))
    faults = 'invert-x invert-y swap-gb ao-as-roughness drop-emission opacity-as-mask ignore-opacity'.split()
    witnesses = {}
    for seat in range(2):
        for col,pixel in enumerate((0,1,1,0)):
            for row in range(2):
                i,side = pixel+2*row, 1 if col<2 else -1
                right = shade(i,side,edited)
                x = span//2-tile//2+col*tile//4
                y = seat*h+h//2-tile//2+row*tile//2
                offset = (y*span+x)*8
                for fault in faults:
                    wrong = shade(i,side,edited,fault)
                    gap = math.dist(right,wrong)
                    if not close(wrong,right) and gap > witnesses.get(fault,(0,))[0]:
                        witnesses[fault] = gap,offset,wrong
                line = struct.pack('<4e', *right)*(tile//4)
                for j in range(tile//2):
                    start = offset+j*span*8
                    hdr[start:start+len(line)] = line
    assert set(witnesses) == set(faults)
    bgra = display_frame(root,w,h,0,hdr)
    print('frozen', w,h,edited,digest(hdr),digest(bgra),list(witnesses),flush=True)
    return [(w,h,tick,hdr,bgra,witnesses,[0,0,0,2]) for tick in (0,1)]


def capture(root):
    if not __debug__:
        raise RuntimeError('enable assertions')
    root.mkdir()
    player = Path('target/release/ax-player'+SUFFIX).resolve()
    exporter = player.with_name('ax-export'+SUFFIX)
    binary = digest(player.read_bytes())
    print('player',binary,'exporter',digest(exporter.read_bytes()),'oracle',digest(Path(__file__).read_bytes()))
    cases = {}
    for edited in (False,True):
        folder = root/('edit' if edited else 'original')
        folder.mkdir()
        cases[edited] = [case for w,h in SIZES for case in oracle(folder,w,h,edited)]
        (folder/'controls.json').write_text(json.dumps([c[5] for c in cases[edited]]))
    for packed in (False,True):
        for edited in (False,True):
            label = ('glb' if packed else 'gltf')+('-edited' if edited else '')
            source,play = root/(label+'-project'),root/label
            project(source,packed,edited)
            out = root/'build.axrom'
            data = export(exporter,source,out)
            assert data == export(exporter,source,out)
            decoded(data,edited)
            rom = digest(data)
            assert (rom == ROM) != edited
            if packed:
                assert data == (root/label.replace('glb','gltf')/'game.axrom').read_bytes()
            play.mkdir()
            out.rename(play/'game.axrom')
            write_pickup_inputs(play)
            for mode in ('run','draw','check-texture'):
                result = run_pickup(player,play,mode=mode,out=mode,backend='Vulkan')
                trace = pickup_trace(result,binary,rom,mode=mode)
                if mode == 'run':
                    baseline = trace
                assert trace == baseline
            frames = verify(play/mode,result,cases[edited],'Vulkan',False,True,imported=True)
            if not edited:
                original = frames
            else:
                for before,after,a,b in zip(original,frames,cases[False],cases[True],strict=True):
                    for old,new,left,right,stride in zip(before,after,a[3:5],b[3:5],(8,4),strict=True):
                        def changes(first,second):
                            return {i for i in range(0,len(first),stride) if first[i:i+stride]!=second[i:i+stride]}
                        expected = changes(left,right)
                        assert expected and changes(old,new) == expected
                print(label,'exact edit footprint and unchanged references passed')


if __name__ == '__main__':
    capture(Path(sys.argv[1]))
