"""Portable pickup import. CPU qualification in CI; explicit Console capture only."""
from compression import zstd
from copy import deepcopy
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

from pickup_support import digest, pack_pickup, pickup_source, pickup_trace, release_pair, run_pickup, write_pickup_inputs
from render_support import BASE, CLEAR, NORMAL, SIZES, brdf, chunk, close, display_frame, linear, mesh, png, verify

PICKUP = Path('examples/pickup')
SUFFIX = '.exe' if sys.platform == 'win32' else ''
TARGET = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve()
DEVKIT = TARGET / 'debug' / ('ax-devkit' + SUFFIX)
ROM = '6e2bfc000824d428af002032a7859760b6d60cd0a6a17905b8ed59831760c6ec'
SKIN_ROM = 'e95030380c5ba2e82f01ce9275216e73140c72aeeb0cc51001994bc5936bb074'
SKIN_EDIT = '1a47745b7a971f9e97c8d4b5caa5c703f9cf361cba0b7c520b3f91424cbcf437'
VARIANTS = 'KHR_materials_variants'
UNLIT = 'KHR_materials_unlit'
UV = 'KHR_texture_transform'
MR = [(15, 144, 96, 13), (31, 168, 77, 17), (39, 108, 177, 51), (56, 199, 48, 77)]
AO = [(48, 97, 55, 11), (99, 31, 66, 12), (172, 88, 44, 13), (224, 64, 92, 14)]
EMIT = [(*c[:3], 37) for c in BASE[:2]] + [(0, 0, 0, 255)]*2
DRAW = '''    draw = function()
        ax.mesh(0, 0, 0, nil)
    end,
}
'''
ANIMATED_DRAW = '''    draw = function()
        local v = ax.view()
        local turn = (v.slot == 2) ~= (v.sample.score[1] > 0)
        ax.mesh(0, 0, 0, nil, if turn then "clip-1" else "clip-0", if turn then 2 else 1)
    end,
}
'''


def rig(doc, view):
    def rows(kind, values, fmt='f'):
        blob = b''.join(struct.pack('<'+len(row)*fmt, *row) for row in values)
        doc['accessors'].append(dict(bufferView=view(blob), componentType=5126 if fmt=='f' else 5121,
                                     count=len(values), type=kind))
        return len(doc['accessors'])-1

    doc['scenes'] = [dict(nodes=[0,1])]
    doc['nodes'] = [dict(mesh=0,skin=0), dict(children=[2]), dict(translation=[.125,0,0])]
    attrs = doc['meshes'][0]['primitives'][0]['attributes']
    attrs.update(JOINTS_0=rows('VEC4', [(0,1,255,255)]*8,'B'), WEIGHTS_0=rows('VEC4',[(.5,.5,0,0)]*8))
    binds = rows('MAT4', [(1,0,0,0, 0,1,0,0, 0,0,1,0, x,0,0,1) for x in (-.125,0)])
    doc['skins'] = [dict(joints=[2,1], skeleton=1, inverseBindMatrices=binds)]
    doc['animations'] = []
    for name, duration, tracks in [
        ('Slide', 2, [(1,'scale',(1,1,1),(1,1,3)), (2,'translation',(.125,0,0),(-.625,0,0))]),
        ('Turn', 4, [(1,'translation',(0,0,0),(.5,0,0)), (1,'rotation',(0,0,0,1),(0,0,1,0))]),
    ]:
        time = rows('SCALAR', [(0,), (duration,)])
        doc['accessors'][time].update(min=[0],max=[duration])
        channels, samplers = [], []
        for node,path,a,b in tracks:
            channels.append(dict(sampler=len(samplers),target=dict(node=node,path=path)))
            samplers.append(dict(input=time,output=rows(f'VEC{len(a)}',[a,b])))
        doc['animations'].append(dict(name=name,channels=channels,samplers=samplers))


def project(source, packed, edited=False, *, green=None, animated=False, extra_count=None, hidden=False):
    source.mkdir()
    name = 'mesh.glb' if packed else 'mesh.gltf'
    manifest = Path('tests/support/pickup.toml').read_text()
    (source/'ax.toml').write_text(f'mesh_source="{name}"\n'+manifest, newline='\n')
    draw = ANIMATED_DRAW if animated else DRAW
    (source/'main.luau').write_text(pickup_source(PICKUP/'main.luau', draw), newline='\n')
    data, views, accessors, images = bytearray(), [], [], []

    def view(blob):
        data.extend(bytes(-len(data) % 4))
        views.append(dict(buffer=0, byteOffset=len(data), byteLength=len(blob)))
        data.extend(blob)
        return len(views)-1

    m = mesh()
    positions = m['positions'] if animated else [(x*2-1,y,z) for x,y,z in m['positions']]
    for kind, rows in [('VEC3', positions), ('VEC3', m['normals']),
                       ('VEC2', m['surface']['uv']), ('VEC4', m['surface']['tangents'])]:
        index = view(b''.join(struct.pack('<'+len(row)*'f', *row) for row in rows))
        accessors.append(dict(bufferView=index, componentType=5126, count=len(rows), type=kind))
    accessors[0].update(min=[-1.25,-.125,0], max=[-.75,.125,0])
    accessors.append(dict(bufferView=view(bytes(sum(m['triangles'], ()))), componentType=5121, count=12, type='SCALAR'))
    base = BASE.copy()
    if hidden:
        base[0] = (*base[0][:3], 0)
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
        if hidden and i == 2:
            blob = png(None, rgb=True, filtered=(b'\0'+bytes(NORMAL[:3])*2)*2)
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
    doc: dict = dict(asset=dict(version='2.0'), scenes=[dict(nodes=[0])], nodes=[dict(translation=[.5,0,0], children=[1]),
               dict(mesh=0, scale=[.5,1,1])], meshes=[dict(primitives=[primitive])], accessors=accessors,
               buffers=[dict(uri='mesh.bin', byteLength=len(data))], bufferViews=views, images=images,
               textures=[dict(sampler=0, source=i) for i in range(5)], samplers=[dict(minFilter=9728, magFilter=9728)],
               materials=[material])
    if animated:
        accessors[0].update(min=[-.125,-.125,0], max=[.125,.125,0])
        rig(doc, view)
        if extra_count is not None:
            accessors.append(dict(bufferView=view(bytes(4)), componentType=5126, count=extra_count, type='SCALAR'))
        doc['buffers'][0]['byteLength'] = len(data)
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


def write_variant_doc(source, packed, doc):
    if packed:
        data = json.loads(json.dumps(doc))
        assert data['buffers'][0].pop('uri') == 'mesh.bin'
        raw = (source/'mesh.glb').read_bytes()
        length = struct.unpack_from('<I', raw, 12)[0]
        chunk = raw[20+length:]
        text = json.dumps(data, separators=(',', ':')).encode()
        text += b' ' * (-len(text) % 4)
        total = 12 + 8 + len(text) + len(chunk)
        (source/'mesh.glb').write_bytes(
            struct.pack('<4sII', b'glTF', 2, total)
            + struct.pack('<I4s', len(text), b'JSON') + text + chunk)
    else:
        (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())


def write_variant_manifest(source, form, packed, selection=None):
    name = 'mesh.glb' if packed else 'mesh.gltf'
    manifest = ('contract = 1\nentry = "main.luau"\nactions = [["move", "button"]]\n'
                '[modes]\npickup-duel = [[2], [2, 1, 1]]\n')
    if form == 'mesh':
        manifest = f'mesh_source="{name}"\nmesh = "pickup"\n' + manifest
    else:
        manifest += f'[{form}]\npickup = "pickup/{name}"\n'
    if selection is not None:
        manifest += f'[material_variants]\npickup = {selection}\n'
    (source/'ax.toml').write_text(manifest, newline='\n')


def variant_project(source, packed, *, form='mesh', selection='"Blue"', required=False,
                    plain=None, names=None, mappings=None, single=False):
    doc = project(source, packed)
    base = doc['materials'][0]
    base['name'] = 'Base'
    blue = deepcopy(base)
    blue['name'] = 'Blue'
    blue['pbrMetallicRoughness'].update(baseColorFactor=[.25, .5, .75, .5],
                                        roughnessFactor=.25, metallicFactor=.75)
    blue['pbrMetallicRoughness']['baseColorTexture']['extensions'] = {
        UV: dict(offset=[.5, 0], scale=[2, 1])}
    blue.update(alphaMode='MASK', alphaCutoff=.25, doubleSided=True)
    blue['normalTexture']['scale'] = .5
    blue['occlusionTexture']['strength'] = .5
    blue['emissiveFactor'] = [.2, .5, .75]
    flat = deepcopy(base)
    flat['name'] = 'Flat'
    flat['extensions'] = {UNLIT: {}}
    flat['pbrMetallicRoughness'].update(baseColorFactor=[1, .25, .75, 1])
    for key in ('normalTexture', 'occlusionTexture', 'emissiveTexture'):
        flat.pop(key, None)
    doc['materials'] = [base, blue, flat]
    variant_names = names or ['Blue', 'Flat']
    doc['extensions'] = {VARIANTS: {'variants': [{'name': name} for name in variant_names]}}
    doc['extensionsUsed'] = [VARIANTS, UV, UNLIT]
    if required:
        doc['extensionsRequired'] = [VARIANTS]
    primitive = doc['meshes'][0]['primitives'][0]
    if plain is not None:
        doc.pop('extensions')
        doc['extensionsUsed'] = [UV, UNLIT]
        doc.pop('extensionsRequired', None)
        parts = [dict(primitive, material=material) for material in plain]
    else:
        if mappings is None:
            mappings = [dict(material=1, variants=[0]), dict(material=2, variants=[1])]
        primitive['extensions'] = {VARIANTS: {'mappings': mappings}}
        parts = [primitive]
        if not single:
            parts += [dict(primitive, material=0),
                      dict(primitive, material=2), dict(primitive, material=1)]
        for part in parts[1:]:
            part.pop('extensions')
    doc['meshes'][0]['primitives'] = parts
    write_variant_doc(source, packed, doc)
    if form != 'mesh':
        folder = source/'pickup'
        folder.mkdir()
        moved = ['mesh.glb'] if packed else ['mesh.gltf', 'mesh.bin'] + [f'image{i}.png' for i in range(5)]
        for name in moved:
            (source/name).rename(folder/name)
    write_variant_manifest(source, form, packed, selection)
    return doc


def emissive_quads(source, materials, assignments, *, variant=None):
    source.mkdir()
    (source/'main.luau').write_text(pickup_source(PICKUP/'main.luau', DRAW), newline='\n')
    data, views, accessors, primitives = bytearray(), [], [], []
    def view(blob, target):
        data.extend(bytes(-len(data) % 4))
        views.append(dict(buffer=0, byteOffset=len(data), byteLength=len(blob), target=target))
        data.extend(blob)
        return len(views) - 1
    def add(kind, rows, fmt, target, *, normalized=False, bounds=None):
        blob = b''.join(struct.pack('<'+len(row)*fmt, *row) for row in rows)
        accessor = dict(bufferView=view(blob, target), componentType={'f':5126,'B':5121,'H':5123}[fmt],
                        count=len(rows), type=kind)
        if normalized:
            accessor['normalized'] = True
        if bounds is not None:
            accessor['min'], accessor['max'] = bounds
        accessors.append(accessor)
        return len(accessors) - 1
    quad = [(-.25,-.125,0), (0,-.125,0), (0,.125,0), (-.25,.125,0)]
    for index, material in enumerate(assignments):
        shift = index * .25
        positions = [(x+shift, y, z) for x, y, z in quad]
        bounds = ([min(p[c] for p in positions) for c in range(3)],
                  [max(p[c] for p in positions) for c in range(3)])
        attrs = dict(
            POSITION=add('VEC3', positions, 'f', 34962, bounds=bounds),
            NORMAL=add('VEC3', [(0,0,1)]*4, 'f', 34962),
            TEXCOORD_0=add('VEC2', [(0,0),(1,0),(1,1),(0,1)], 'f', 34962),
            COLOR_0=add('VEC4', [(255,255,255,0)]*4, 'B', 34962, normalized=True),
        )
        indices = [(i,) for i in (0,1,2,0,2,3)]
        primitives.append(dict(attributes=attrs, indices=add('SCALAR', indices, 'H', 34963),
                               material=material))
    doc = dict(asset=dict(version='2.0'), scene=0, scenes=[dict(nodes=[0])], nodes=[dict(mesh=0)],
               meshes=[dict(primitives=primitives)], accessors=accessors, bufferViews=views,
               buffers=[dict(uri='mesh.bin', byteLength=len(data))],
               images=[dict(uri='image0.png')], textures=[dict(sampler=0, source=0)],
               samplers=[dict(minFilter=9728, magFilter=9728)], materials=materials)
    selection = None
    if variant is not None:
        name, material = variant
        assert len(primitives) == 2
        doc['extensions'] = {VARIANTS: {'variants': [{'name': name}]}}
        doc['extensionsUsed'] = [VARIANTS]
        primitives[1]['extensions'] = {VARIANTS: {'mappings': [
            dict(material=material, variants=[0])]}}
        selection = json.dumps(name)
    (source/'mesh.bin').write_bytes(data)
    (source/'image0.png').write_bytes(png([(255,255,255,255)]*4))
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    write_variant_manifest(source, 'mesh', False, selection)
    return doc


def vertex_rows(rom, primitive_count):
    envelope = struct.unpack_from('<H', rom, 4)[0]
    start = 20 + sum(struct.unpack_from('<II', rom, 8))
    if envelope < 7:
        assert envelope == 3 and primitive_count == 1
        records = [rom[start:]]
    else:
        assert envelope == 9
        assert struct.unpack_from('<5I', rom, start) == (0, 0, 0, 0, primitive_count)
        at, records = start + 20, []
        for _ in range(primitive_count):
            size = struct.unpack_from('<I', rom, at)[0]
            records.append(rom[at+4:at+4+size])
            at += 4 + size
    result = []
    for record in records:
        version, target, stride, count = struct.unpack_from('<HBBI', record)
        assert version == 12 and target & 0x80 and (target & 0x7f) in (4, 10) and stride == 24
        body = zstd.ZstdDecompressor().decompress(record[63:-32])
        result.append([struct.unpack_from('<4H', body, i*stride+16) for i in range(count)])
    return result


def export(exe, source, out, error=None, *, animated=False, dark=False):
    r = subprocess.run([exe, 'export', source, out], capture_output=True, text=True, timeout=30)
    if error:
        assert r.returncode == 1 and error in r.stderr and 'mesh.' in r.stderr, (error, r.stderr)
    else:
        assert r.returncode == 0, r.stderr
        original = sum(p.stat().st_size for p in source.iterdir() if p.suffix in ('.png','.bin','.glb','.gltf'))
        resident, gpu = (1378,880) if animated else (663,608) if dark else (716,624)
        assert f'original={original} compiled={resident} ' in r.stdout and f'resident={resident} planned_gpu={gpu}' in r.stdout, r.stdout
        print(r.stdout.splitlines()[2], digest(out.read_bytes()))
    return out.read_bytes()


def variant_export(source, out, reason=None, field='mesh.'):
    r = subprocess.run([DEVKIT, 'export', source, out], capture_output=True, text=True, timeout=30)
    if reason is None:
        assert r.returncode == 0, r.stderr
    else:
        assert r.returncode == 1, (reason, r.stdout, r.stderr)
        assert reason in r.stderr, (reason, r.stderr)
        if field:
            assert field in r.stderr, (field, r.stderr)
    return out.read_bytes()


def frame(data):
    return zstd.compress(data, options={zstd.CompressionParameter.checksum_flag: 1})


def geometry(record, skin):
    stride = 26 if skin else 16
    assert struct.unpack_from('<HBBII6f', record) == (12,10,stride,8,12,-.125,-.125,0,.125,.125,0)
    assert struct.unpack_from('<4f', record, 47) == (-1,0,-1,0)
    body = zstd.decompress(record[63:-32])
    assert len(body) == struct.unpack_from('<I', record, 43)[0] == (751 if skin else 265)
    m = mesh()
    for i in range(8):
        x,y,z,nx,ny,u,v,t = struct.unpack_from('<3H2h3H', body, i*stride)
        assert math.dist((x/65535*.25-.125,y/65535*.25-.125,z), m['positions'][i]) <= .00005
        assert (u/65535-1,v/65535-1) == m['surface']['uv'][i]
        assert nx == 0 and abs(ny/32767-3/7) < 1/32767
        # +X with negative sign on the left, -X with positive sign on the right.
        assert t == (0x8000 if i<4 else 0x4000)
        if skin:
            assert struct.unpack_from('<4B3H', body, i*stride+16) == (1,0,0,0,16384,32768,32768)
    assert struct.unpack_from('<12H', body, 8*stride) == sum(m['triangles'], ())
    return body[material_header(body, 8*stride+24):]


def decoded_skin(record):
    body = geometry(record, True)
    # Parent first despite reversed source slots. Check every joint and key.
    tail = struct.pack('<BH5sfH4sfI', 1,5,b'Slide',2,4,b'Turn',4,2)
    for x in (0,-.125):
        tail += struct.pack('<16f',1,0,0,0, 0,1,0,0, 0,0,1,0, x,0,0,1)
    tail += struct.pack('<I10fBB', 0xffffffff,0,0,0, 0,0,0,1, 1,1,1, 1,2)
    tail += struct.pack('<BBI8f', 2,2,2, 0,2, 1,1,1, 1,1,3)
    tail += struct.pack('<BBI8f', 0,2,2, 0,4, 0,0,0, .5,0,0)
    tail += struct.pack('<BBI10f', 1,2,2, 0,4, 0,0,0,1, 0,0,1,0)
    tail += struct.pack('<I10fBB', 0,.125,0,0, 0,0,0,1, 1,1,1, 1,0)
    tail += struct.pack('<BBI8f', 0,2,2, 0,2, .125,0,0, -.625,0,0)
    assert body[64:] == tail
    return body[:64]


def material_header(body, offset):
    # Six unit factors, base/ORM/normal, linear emissive RGB and its own map.
    assert struct.unpack_from('<6fB3f3I', body, offset) == (1,1,1,1,1,1,103,1,1,1,2,2,4)
    return offset + 37 + 12


def decoded(rom, edited=False, *, animated=False):
    # Independent v12 wire landmarks, not the exporter's unpacker.
    manifest, script = struct.unpack_from('<II', rom, 8)
    record = rom[20+manifest+script:]
    assert digest(record[:-32]) == record[-32:].hex()
    assert record[36:43] == b'\x06pickup'
    pixels = decoded_skin(record) if animated else geometry(record, False)
    layers = list(struct.iter_unpack('4B', pixels))
    base = BASE.copy()
    if edited:
        base[2] = (214,37,83,128)
    assert layers == base + [(48,144,96,255),(99,168,77,255),(172,108,177,255),(224,199,48,255)] + [NORMAL]*4 + [(*c[:3],255) for c in EMIT]


class MaterialImport(unittest.TestCase):
    def test_shared_png_source(self):
        with tempfile.TemporaryDirectory() as folder:
            src, out = Path(folder)/'p', Path(folder)/'paint.axrom'
            doc = project(src, False)
            doc['images'][4] = dict(uri='image%30.png')
            (src/'mesh.gltf').write_bytes(json.dumps(doc).encode())
            core = sum((src/f).stat().st_size for f in (
                'mesh.gltf', 'mesh.bin', 'image1.png', 'image2.png', 'image3.png'))
            shared = (src/'image0.png').stat().st_size

            def report():
                return subprocess.check_output([DEVKIT, 'export', src, out], text=True)

            self.assertIn(f'original={core+shared} compiled=716 ', report())
            with (src/'ax.toml').open('a') as manifest:
                manifest.write('\n[atlases]\n7="image0.png"\n')
            result = report()
            self.assertIn(f'atlas image0.png id=7 original={shared} compiled=16 ', result)
            self.assertIn(f'original={core} compiled=716 ', result)
            self.assertIn('image image0.png source_alias=atlas.7 original=shared', result)

    def test_generated_tangents(self):
        # The same two mirrored panels, first with authored frames and then
        # with the two seam vertices shared. Check packed bytes, including
        # per-vertex paint, skin weights, handedness and rigid node scale.
        for skin in (False, True):
            with self.subTest(skin=skin), tempfile.TemporaryDirectory() as folder:
                src, out = Path(folder)/'p', Path(folder)/'glass.axrom'
                doc = project(src, False, animated=skin)
                prim = doc['meshes'][0]['primitives'][0]
                attrs = prim['attributes']
                views, acc = doc['bufferViews'], doc['accessors']
                buf = bytearray((src/'mesh.bin').read_bytes())

                def bake():
                    (src/'mesh.bin').write_bytes(buf)
                    (src/'mesh.gltf').write_text(json.dumps(doc))
                    return export(DEVKIT, src, out, animated=skin)

                # With V decreasing up the panel, glTF W is +1 on the left.
                for i in range(8):
                    struct.pack_into('<f', buf, views[3]['byteOffset']+16*i+12, 1 if i < 4 else -1)
                attrs['COLOR_0'] = len(acc)
                acc.append(dict(bufferView=len(views), componentType=5121, count=8, type='VEC4', normalized=True))
                views.append(dict(buffer=0, byteOffset=len(buf), byteLength=32))
                for red in [0,64,128,192,64,255,0,128]:
                    buf.extend([red,255,127,255])
                doc['buffers'][0]['byteLength'] = len(buf)
                reference = bake()

                # The attribute is absent even when its old accessor is still present.
                del attrs['TANGENT']
                for i in attrs.values():
                    acc[i]['count'] = 6
                    start, step = views[i]['byteOffset'], views[i]['byteLength']//8
                    buf[start+4*step:start+6*step] = buf[start+5*step:start+7*step]
                index = views[4]['byteOffset']
                buf[index+6:index+12] = bytes([1,4,5,1,5,2])
                self.assertEqual(bake(), reference)
                buf[index] = 6
                (src/'mesh.bin').write_bytes(buf)
                self.assertEqual(export(DEVKIT, src, out, 'index out of range'), reference)
                buf[index] = 0
                start = views[2]['byteOffset']
                buf[start:start+48] = bytes(48)
                (src/'mesh.bin').write_bytes(buf)
                self.assertEqual(export(DEVKIT, src, out, 'cannot derive TANGENT'), reference)

    def test_painted_skin(self):
        with tempfile.TemporaryDirectory() as folder:
            src, out = Path(folder)/'p', Path(folder)/'paint.axrom'
            doc = project(src, False, animated=True)
            doc['materials'] = [dict(doubleSided=True, pbrMetallicRoughness=dict(
                baseColorTexture=dict(index=0), baseColorFactor=[.5,1,1,1],
                roughnessFactor=.75, metallicFactor=0))]
            doc['textures'] = doc['textures'][:1]
            doc['images'] = [dict(uri='Wet%20paint.png')]
            doc['samplers'][0]['minFilter'] = 9984
            del doc['meshes'][0]['primitives'][0]['attributes']['TANGENT']
            data = (src/'image0.png').read_bytes()
            (src/'Wet paint.png').write_bytes(data[:33]+chunk(b'sRGB', b'\0')+data[33:])
            (src/'mesh.gltf').write_bytes(json.dumps(doc).encode())
            subprocess.run([DEVKIT, 'export', src, out], check=True, capture_output=True)
            report = json.loads(subprocess.check_output([DEVKIT,'inspect','rom',out]))
            material = report['mesh']['material']
            self.assertEqual(material, dict(base=[.5,1,1,1], roughness=.75, metallic=0,
                                            maps=[1,0,0,0], emissive=[0,0,0], double_sided=True, linear=False))
            self.assertEqual(report['mesh']['images']['rgba8_bytes'], 16)
            self.assertEqual(report['mesh']['clips']['ids'], ['clip-0','clip-1'])

    def test_unlit(self):
        for animated in (False, True):
            with self.subTest(animated=animated), tempfile.TemporaryDirectory() as folder:
                src, out = Path(folder)/'p', Path(folder)/'sign.axrom'
                doc = project(src, False, animated=animated)
                unlit = 'KHR_materials_unlit'
                doc['extensionsUsed'] = doc['extensionsRequired'] = [unlit]
                mat = doc['materials'][0]
                mat.update(extensions={unlit:{}}, alphaMode='MASK', doubleSided=True)
                mat['normalTexture']['scale'] = .5
                doc['textures'][2].pop('sampler')
                doc['samplers'][0].update(minFilter=9985)  # nearest up close, linear at distance
                del doc['meshes'][0]['primitives'][0]['attributes']['NORMAL']
                path = src/'mesh.gltf'
                path.write_text(json.dumps(doc))
                subprocess.run([DEVKIT,'export',src,out], check=True, capture_output=True)
                mesh = json.loads(subprocess.check_output([DEVKIT,'inspect','rom',out]))['mesh']
                self.assertEqual(mesh['images']['rgba8_bytes'], 16)
                self.assertEqual(mesh['material'], dict(base=[1]*4, unlit=True, roughness=1, metallic=1,
                    maps=[1,0,0,0], emissive=[0]*3, double_sided=True, linear=False, min_linear=True, alpha_cutoff=.5))
                good = out.read_bytes()
                mat['normalTexture']['index'] = len(doc['textures'])
                path.write_text(json.dumps(doc))
                self.assertEqual(export(DEVKIT,src,out,'invalid texture reference'), good)
                del doc['extensionsUsed']
                path.write_text(json.dumps(doc))
                self.assertEqual(export(DEVKIT,src,out,'include '+unlit), good)

    def test_thin_glass(self):
        with tempfile.TemporaryDirectory() as folder:
            src, out = Path(folder)/'p', Path(folder)/'glass.axrom'
            doc = project(src, False, animated=True)
            strength, glass = 'KHR_materials_emissive_strength', 'KHR_materials_transmission'
            doc['extensionsUsed'] = [strength, glass]
            doc['extensionsRequired'] = [glass, strength]
            # The ORM red comes from AO, so the original MR red needs its own layer.
            pane = dict(transmissionFactor=.75, transmissionTexture=dict(index=1))
            doc['materials'][0].update(alphaMode='MASK', alphaCutoff=.25,
                extensions={strength:dict(emissiveStrength=2), glass:pane})
            def save():
                (src/'mesh.gltf').write_bytes(json.dumps(doc).encode())
            def inspect():
                save()
                subprocess.run([DEVKIT,'export',src,out], check=True, capture_output=True)
                return json.loads(subprocess.check_output([DEVKIT,'inspect','rom',out]))['mesh']
            for texture, layer in [(1,5), (0,1), (3,2), (2,3), (4,4)]:
                pane['transmissionTexture']['index'] = texture
                mesh = inspect()
                self.assertEqual(mesh['images']['rgba8_bytes'], 16*max(4,layer))
                m = mesh['material']
                self.assertEqual(m['transmission'], dict(factor=.75, map=layer))
                self.assertEqual(m['alpha_cutoff'], .25)
                self.assertEqual(m['emissive'], [2]*3)
            # Tint and strength use different channels of the same finish.
            # The strength in an emissive PNG must survive alpha removal.
            spec = 'KHR_materials_specular'
            doc['extensionsUsed'].append(spec)
            doc['materials'][0]['normalTexture']['scale'] = .15299999713897705
            doc['materials'][0]['occlusionTexture']['strength'] = .5
            paint = doc['materials'][0]['extensions']
            paint[spec] = dict(specularColorFactor=[2,1,.5], specularFactor=.25,
                               specularColorTexture=dict(index=0),specularTexture=dict(index=4))
            pane['transmissionTexture']['index'] = 1
            mesh = inspect()
            self.assertEqual(mesh['images']['rgba8_bytes'], 6*16)
            self.assertAlmostEqual(mesh['material']['normal_scale'], .153)
            self.assertEqual(mesh['material']['occlusion_strength'], .5)
            self.assertEqual(mesh['material']['specular'],
                             dict(factor=.25,color=[2,1,.5],color_map=1,map=6))
            # Same pixel count, different dimensions. Neither AO with MR nor
            # tint with strength can share a texel grid on this animated skin.
            paint[spec]['specularColorTexture'] = dict(index=3)
            (src/'image2.png').write_bytes(png(None, size=(4,1), filtered=b'\0'+bytes(NORMAL)*4))
            (src/'image3.png').write_bytes(png(None, size=(1,4),
                filtered=b''.join(b'\0'+bytes(pixel) for pixel in AO)))
            mesh = inspect()
            self.assertEqual(mesh['images']['layer_sizes'], [[2,2],[2,2],[4,1],[2,2]]+[[1,4],[2,2]]*2)
            self.assertEqual(mesh['images']['rgba8_bytes'], 8*16)
            self.assertEqual(mesh['material']['occlusion_map'], 5)
            self.assertEqual(mesh['material']['transmission']['map'], 6)
            self.assertEqual(mesh['material']['specular'],
                             dict(factor=.25,color=[2,1,.5],color_map=7,map=8))
            good = out.read_bytes()
            # Optional optics can use core glTF's dielectric without losing
            # the skinned pane's transmission, independent maps or reflection.
            ior = 'KHR_materials_ior'
            doc['extensionsUsed'].append(ior)
            paint[ior] = dict(ior=1.49)
            self.assertEqual(inspect(), mesh)
            self.assertEqual(out.read_bytes(), good)
            doc['extensionsRequired'].append(ior)
            save()
            self.assertEqual(export(DEVKIT,src,out,'unsupported required extension "'+ior+'"'), good)
            doc['extensionsRequired'].pop()
            paint[ior]['ior'] = .5
            save()
            self.assertEqual(export(DEVKIT,src,out,ior), good)
            del paint[ior]
            doc['extensionsUsed'].pop()
            for key, value in [('specularFactor',1.1),('specularColorFactor',[0,-1,1])]:
                paint[spec][key] = value
                save()
                self.assertEqual(export(DEVKIT,src,out,key), good)
                del paint[spec][key]
            del paint[spec]
            del pane['transmissionFactor']
            self.assertNotIn('transmission', inspect()['material'])
            good = out.read_bytes()
            # Validate even dormant texture references. A rejected refresh keeps the old ROM.
            for change, reason in [
                (dict(transmissionTexture=dict(index=5)), 'invalid texture reference'),
                (dict(transmissionTexture=dict(index=0,texCoord=1)), 'incompatible UVs'),
                (dict(transmissionTexture=[0]), 'expected named objects'),
                (dict(transmissionFactor=1.01), 'transmissionFactor'),
                (dict(transmissionFactor=1e-90), 'transmissionFactor'),
            ]:
                doc['materials'][0]['extensions'][glass] = change
                save()
                self.assertEqual(export(DEVKIT,src,out,reason), good)
            doc['extensionsUsed'] = [strength]
            save()
            self.assertEqual(export(DEVKIT,src,out,'include '+glass), good)

    def test_painted_screen(self):
        with tempfile.TemporaryDirectory() as folder:
            src, out = Path(folder)/'p', Path(folder)/'screen.axrom'
            doc = project(src, False)
            script = src/'main.luau'
            script.write_bytes(script.read_bytes().replace(b'ax.mesh(0, 0, 0, nil)',
                b'ax.model("pickup", {1,0,0,0,1,0,0,0,1,0,0,0}, {materials={Display={emission_scale=0}}})'))
            doc['images'] = doc['images'][:1]
            doc['textures'] = doc['textures'][:1]
            doc['samplers'] = [dict(magFilter=9729, minFilter=9729)]
            strength = 'KHR_materials_emissive_strength'
            doc['extensionsUsed'] = doc['extensionsRequired'] = [strength]
            paint = dict(baseColorTexture=dict(index=0))
            lit = dict(pbrMetallicRoughness=paint, emissiveTexture=dict(index=0),
                       emissiveFactor=[.5,.89,1], extensions={strength:dict(emissiveStrength=6)})
            doc['materials'] = [dict(lit, name='Display'), dict(pbrMetallicRoughness=paint, name='Housing')]
            parts = doc['meshes'][0]['primitives']
            parts.append(dict(parts[0], material=1))
            # The same base image serves two finishes. Linear vertex tint
            # affects both surfaces, independent emission only the first.
            path = src/'mesh.bin'
            data = path.read_bytes()
            colors = bytes([0,64,255,0, 128,192,0,255])*4
            parts[0]['attributes']['COLOR_0'] = len(doc['accessors'])
            doc['accessors'].append(dict(bufferView=len(doc['bufferViews']), count=8,
                                         type='VEC4', componentType=5121, normalized=True))
            doc['bufferViews'].append(dict(buffer=0, byteOffset=len(data), byteLength=len(colors)))
            path.write_bytes(data+colors)
            doc['buffers'][0]['byteLength'] += len(colors)
            asset = src/'mesh.gltf'
            asset.write_bytes(json.dumps(doc).encode())
            subprocess.run([DEVKIT,'export',src,out], check=True, capture_output=True)
            report = json.loads(subprocess.check_output([DEVKIT,'inspect','rom',out]))
            self.assertEqual(report['models']['assets']['pickup']['materials'],
                             dict(names=['Display','Housing'], slots=[1,2]))
            console = DEVKIT.with_name('ax-console'+SUFFIX)
            write_pickup_inputs(out.parent)
            run_pickup(console, out.parent, mode='draw', out='blackout', cart='screen')
            first, second = report['meshes']
            self.assertEqual(first['images']['rgba8_bytes'], 16)
            self.assertEqual(first['material']['maps'], [1,0,0,1])
            self.assertLess(math.dist(first['material']['emissive'], [3,5.34,6]), 1e-6)
            self.assertEqual(second['layer_source'], 1)
            self.assertEqual(second['material']['maps'], [1,0,0,0])
            self.assertEqual(second['material']['emissive'], [0,0,0])
            good = out.read_bytes()
            # Envelope 9, empty audio, trackers, scene and atlases. Read the
            # first v12 surface directly to catch lost tint or leaked alpha.
            start = 20 + sum(struct.unpack_from('<II', good, 8))
            self.assertEqual(struct.unpack_from('<5I', good, start), (0,0,0,0,2))
            def check_tint(rom, opaque):
                record = rom[start+24:]
                self.assertEqual(struct.unpack_from('<HBBI', record), (12,0x8a,24,8))
                rows = zstd.ZstdDecompressor().decompress(record[63:])
                for i, (r,g,b,a) in enumerate(struct.iter_unpack('4B', colors)):
                    self.assertEqual(struct.unpack_from('<4H', rows, 24*i+16),
                                     (r*257, g*257, b*257, 65535 if opaque else a*257))
            check_tint(good, True)
            # Different cutoffs keep a single image and the original vertex alpha.
            masked = [dict(m, alphaMode='MASK') for m in doc['materials']]
            masked[1]['alphaCutoff'] = .75
            asset.write_bytes(json.dumps(dict(doc, materials=masked)).encode())
            gate = out.with_name('gate.axrom')
            subprocess.run([DEVKIT,'export',src,gate], check=True, capture_output=True)
            first, second = json.loads(subprocess.check_output([DEVKIT,'inspect','rom',gate]))['meshes']
            self.assertEqual(second['layer_source'], 1)
            self.assertEqual([part['material']['alpha_cutoff'] for part in (first,second)], [.5,.75])
            check_tint(gate.read_bytes(), False)
            # 0.5 would decode as 32768/65535, passing the first cutoff.
            exact = json.loads(asset.read_bytes())
            exact['materials'][0]['alphaCutoff'] = .500001
            exact['accessors'][-1].update(componentType=5126, normalized=False)
            rgba = struct.pack('<4f', 1,1,1,.5)*8
            exact['bufferViews'][-1]['byteLength'] = len(rgba)
            exact['buffers'][0]['byteLength'] = len(data)+len(rgba)
            asset.write_bytes(json.dumps(exact).encode())
            path.write_bytes(data+rgba)
            subprocess.run([DEVKIT,'export',src,gate], check=True, capture_output=True)
            parts_report = json.loads(subprocess.check_output([DEVKIT,'inspect','rom',gate]))['meshes']
            self.assertEqual(parts_report[0]['packing'], 'compact-surface-v12')
            rows = zstd.ZstdDecompressor().decompress(gate.read_bytes()[start+24+63:])
            self.assertEqual(struct.unpack_from('<H', rows, 22)[0],32768)
            path.write_bytes(data+colors)
            # Validate the name ranges, search order and primitive slots
            # before loading any callbacks that read the immutable index.
            at = start+20
            for _ in parts:
                at += 4+struct.unpack_from('<I', good, at)[0]
            table = zstd.decompress(good[at+4:-32])
            self.assertEqual(table[48:62], b'DisplayHousing')
            for pos, value in [(32,15), (44,0), (62,3)]:
                bad = bytearray(table)
                struct.pack_into('<I', bad, pos, value)
                section = good[at:at+4]+frame(bad)
                (out.parent/'bad.axrom').write_bytes(good[:at]+section+bytes.fromhex(digest(section)))
                error = run_pickup(console, out.parent, mode='draw', out=f'bad-{pos}', cart='bad', code=3)
                self.assertEqual(error['reason'], 'admission')
            for bad, reason in [(dict(normalized=False), 'COLOR_0'), (dict(count=7), 'COLOR_0')]:
                asset.write_bytes(json.dumps(dict(doc, accessors=doc['accessors'][:-1]+[
                    dict(doc['accessors'][-1], **bad)])).encode())
                self.assertEqual(export(DEVKIT,src,out,reason), good)
            lit['extensions'][strength]['emissiveStrength'] = 'level'
            for token in ('-1', '1e-400', '-1e-400', '2e-150'):
                asset.write_bytes(json.dumps(doc).replace('"level"', token).encode())
                self.assertEqual(export(DEVKIT,src,out,'emissiveStrength'), good)

    def test_unused_accessor_extent(self):
        exe = DEVKIT
        for name in ('mesh.gltf', 'mesh.glb'):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                out = root/'game.axrom'
                packed = name == 'mesh.glb'
                project(root/'good', packed, animated=True)
                good = export(exe, root/'good', out, animated=True)
                self.assertEqual(digest(good), SKIN_ROM)
                for count in (4294967295, 2, 0):
                    source = root/str(count)
                    project(source, packed, edited=True, animated=True, extra_count=count)
                    self.assertEqual(export(exe, source, out, f'{name}: accessor count exceeds bufferView or is zero'), good)
                project(root/'retry', packed, edited=True, animated=True, extra_count=1)
                self.assertEqual(digest(export(exe, root/'retry', out, animated=True)), SKIN_EDIT)

    def reject_bad_png(self, exe, source, out, rom):
        asset = source/'mesh.glb'
        blob = asset.read_bytes()
        bad = bytearray(blob)
        bad[bad.index(b'IDAT')+4] ^= 1
        asset.write_bytes(bad)
        self.assertEqual(export(exe, source, out, 'mesh.glb: material 0: image 0: bad PNG CRC'), rom)
        asset.write_bytes(blob)

    def test_textured_skin(self):
        exe = DEVKIT
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            out = root/'game.axrom'
            for packed in (False, True):
                source = root/str(packed)
                doc = project(source, packed, animated=True)
                rom = export(exe, source, out, animated=True)
                self.assertEqual(rom, export(exe, source, out, animated=True))
                decoded(rom, animated=True)
                self.assertEqual(digest(rom), SKIN_ROM)
                if not packed:
                    reference = rom
                    self.skin_refusals(exe, source, out, rom, doc)
                else:
                    self.reject_bad_png(exe,source,out,rom)
                self.assertEqual(rom, reference)
                tiny = root/f'tiny-{packed}'
                project(tiny, packed, green=(1,'1e-400'), animated=True)
                self.assertEqual(export(exe,tiny,out,'material 0: emissiveFactor'),rom)
                self.assertEqual(rom, export(exe, source, out, animated=True))
                edit = root/f'edit-{packed}'
                project(edit, packed, True, animated=True)
                edited = export(exe, edit, root/'edit.axrom', animated=True)
                decoded(edited, True, animated=True)
                self.assertEqual(digest(edited), SKIN_EDIT)
            play = root/'play'
            play.mkdir()
            out.rename(play/'game.axrom')
            write_pickup_inputs(play)
            console = exe.with_name('ax-console'+SUFFIX)
            binary = digest(console.read_bytes())
            # Recompute both checksums: admission must check each region itself.
            manifest, stored = struct.unpack_from('<II',rom,8)
            at = 20+manifest+stored
            body = zstd.decompress(rom[at+63:-32])
            # Mirrored seam, invalid joint, decreasing cumulative weight,
            # damaged factors, image count and animation duration.
            for pos, fmt, value in [(14,'<H',0), (16,'B',2), (22,'<H',1),
                                    (232+24,'B',231), (232+25,'<f',math.nan), (232+29,'<f',-1),
                                    (269+8,'<I',2), (345+18,'<f',5)]:
                bad = bytearray(body)
                struct.pack_into(fmt,bad,pos,value)
                record = rom[at:at+63]+frame(bad)
                (play/'bad.axrom').write_bytes(rom[:at]+record+bytes.fromhex(digest(record)))
                error = run_pickup(console, play, mode='run', out=f'bad-{pos}', cart='bad', code=3)
                self.assertEqual(error['reason'],'admission')
                self.assertFalse(error['initialized'])
            script = source/'main.luau'
            entry = script.read_bytes()
            script.write_bytes(entry.replace(b'clip-1', b'Turn'))
            export(exe, source, play/'named.axrom', animated=True)
            run_pickup(console, play, mode='draw', out='named-clip', cart='named')
            script.write_bytes(entry.replace(b'clip-1', b'turn'))
            export(exe, source, play/'bad.axrom', animated=True)
            error = run_pickup(console, play, mode='draw', out='bad-clip', cart='bad', code=4)
            self.assertEqual(error['phase'], 'draw')
            self.assertIn("unknown clip 'turn' on 'pickup'", error['detail'])
            self.assertEqual(error['game_line'], entry[:entry.index(b'clip-1')].count(b'\n') + 1)
            for name, setting, expected in [
                ('layer', b'base_map=5', "base_map=5"),
                ('private', b'normal="private/hidden.png"', "normal=<non-number>"),
            ]:
                script.write_bytes(entry.replace(b'nil, if turn', b'{'+setting+b'}, if turn'))
                export(exe, source, play/'bad.axrom', animated=True)
                bad = run_pickup(console, play, mode='draw', out=name, cart='bad', code=4)
                self.assertEqual((bad['reason'], bad['game_line']), ('guest_error', error['game_line']))
                for field in ['ax.mesh', 'pickup', expected, '1 to 4']:
                    self.assertIn(field, bad['detail'])
                self.assertNotIn('hidden.png', bad['detail'])
            run = run_pickup(console, play, mode='run', out='run')
            draw = run_pickup(console, play, mode='draw', out='draw')
            self.assertEqual(pickup_trace(run, binary, digest(rom), mode='run'),
                             pickup_trace(draw, binary, digest(rom), mode='draw'))

    def skin_refusals(self, exe, source, out, rom, doc):
        asset = source/'mesh.gltf'
        original = asset.read_bytes()
        # In glTF the skeleton supplies placement. A mesh leaf must not offset it twice.
        placed = json.loads(original)
        placed['nodes'][0]['translation'] = [1, 0, 0]
        asset.write_bytes(json.dumps(placed).encode())
        self.assertEqual(export(exe, source, out, animated=True), rom)
        for reason, mutate in [
            ('EXT_missing', lambda d: d.update(extensionsRequired=['EXT_missing'])),
            ('material 0: incompatible sampler', lambda d: d['samplers'][0].update(wrapT=33071)),
            ('material 0: disallowed image URI', lambda d: d['images'][0].update(uri='../image0.png')),
            ('material 0: incompatible UVs', lambda d: d['materials'][0]['occlusionTexture'].update(texCoord=1)),
            ('invalid animation sampler', lambda d: d['animations'][1]['channels'][0].update(sampler=99)),
            ('animate the rig', lambda d: d['animations'][1]['channels'][0]['target'].update(node=0)),
            ('shared vertex bufferView requires byteStride', lambda d: d['accessors'][2].update(bufferView=6)),
        ]:
            bad = json.loads(original)
            mutate(bad)
            asset.write_bytes(json.dumps(bad).encode())
            self.assertEqual(export(exe,source,out,reason),rom)
        asset.write_bytes(original)
        buf = source/'mesh.bin'
        data = buf.read_bytes()
        for index, value, reason in [(6,math.nan,'weight'),(6,.125,'sum'),(7,0,'inverse bind')]:
            bad = bytearray(data)
            struct.pack_into('<f',bad,doc['bufferViews'][index]['byteOffset'],value)
            buf.write_bytes(bad)
            self.assertEqual(export(exe,source,out,reason),rom)
        buf.write_bytes(data)
        image = source/'image0.png'
        saved = image.read_bytes()
        image.write_bytes(png(BASE,(2**32-1,2**32-1)))
        self.assertEqual(export(exe,source,out,'mesh.gltf: material 0: image 0: empty or oversized'),rom)
        image.write_bytes(saved)

    def test_emission_underflow(self):
        exe = DEVKIT
        for packed in (False, True):
            with self.subTest(packed=packed), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                out = root/'game.axrom'
                project(root/'zero', packed, green=(1,0))
                zero = export(exe, root/'zero', out, dark=True)
                project(root/'black', packed, green=(1,'1e0'))
                self.assertNotEqual(export(exe, root/'black', out), zero)  # green light on black paint
                for token in ('0e-400', '-0.00E+23', '0.000e-324'):
                    project(root/token, packed, green=(1,token))
                    self.assertEqual(export(exe, root/token, out, dark=True), zero)
                project(root/'good', packed)
                good = export(exe, root/'good', out)
                self.assertNotEqual(good, zero)
                name = 'mesh.glb' if packed else 'mesh.gltf'
                error = f'{name}: material 0: emissiveFactor'
                for green in [(255,1e-323), (1,1e-310), (1,1e-323), (1,'5e-324'), (0,1e-323)]:
                    source = root/str(green)
                    project(source, packed, green=green)
                    self.assertEqual(export(exe, source, out, error), good)
                for token in ('2.4703282292062328e-324', '1e-400', '-1e-400', '-5e-324', '1.00001'):
                    with self.subTest(token=token):
                        project(root/token, packed, green=(1,token))
                        self.assertEqual(export(exe, root/token, out, f'{name}: material 0: emissiveFactor'), good)
                self.assertEqual(export(exe, root/'good', out), good)

    def test_hidden_rgb(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for packed in (False, True):
                source = root/str(packed)
                project(source, packed, hidden=True)
                rom = export(DEVKIT, source, root/'game.axrom')
                if not packed:
                    reference = rom
                self.assertEqual(rom, reference)
                manifest, script = struct.unpack_from('<II', rom, 8)
                pixels = geometry(rom[20+manifest+script:], False)
                self.assertEqual(pixels[:4], bytes((*BASE[0][:3], 0)))
                self.assertEqual(pixels[32:48], bytes(NORMAL)*4)

    def test_material_variants(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            out = root/'game.axrom'
            # Plain glTF material assignments are the byte-for-byte controls.
            controls = {}
            for packed in (False, True):
                for name, assignment in [('default', [0, 0, 2, 1]), ('Blue', [1, 0, 2, 1]),
                                         ('Flat', [2, 0, 2, 1])]:
                    src = root/f'plain-{packed}-{name}'
                    variant_project(src, packed, plain=assignment, selection=None)
                    controls[packed, name] = variant_export(src, root/f'plain-{packed}-{name}.axrom')
            self.assertNotEqual(controls[False, 'default'], controls[False, 'Blue'])
            self.assertNotEqual(controls[False, 'Blue'], controls[False, 'Flat'])

            selected = {}
            for packed in (False, True):
                for required in (False, True):
                    src = root/f'variant-{packed}-{required}'
                    variant_project(src, packed, required=required, selection='"Blue"')
                    path = root/f'variant-{packed}-{required}.axrom'
                    rom = variant_export(src, path)
                    self.assertEqual(rom, controls[packed, 'Blue'])
                    self.assertEqual(variant_export(src, path), rom)
                    selected[packed, required] = rom
            for key in [(True, False), (False, True), (True, True)]:
                self.assertEqual(selected[False, False], selected[key])

            mesh = json.loads(subprocess.check_output([DEVKIT, 'inspect', 'rom', root/'variant-False-False.axrom']))
            self.assertEqual(mesh['models']['assets']['pickup']['materials'],
                             dict(names=['Base', 'Blue', 'Flat'], slots=[2, 1, 3, 2]))
            parts = mesh['meshes']
            self.assertEqual(len(parts), 4)
            self.assertEqual(parts[0]['material']['base'], [.25, .5, .75, .5])
            self.assertEqual(parts[0]['material']['roughness'], .25)
            self.assertEqual(parts[0]['material']['metallic'], .75)
            self.assertEqual(parts[0]['material']['alpha_cutoff'], .25)
            self.assertTrue(parts[0]['material']['double_sided'])
            self.assertAlmostEqual(parts[0]['material']['normal_scale'], .5)
            self.assertEqual(parts[0]['material']['occlusion_strength'], .5)
            for actual, expected in zip(parts[0]['material']['emissive'], [.2, .5, .75]):
                self.assertAlmostEqual(actual, expected)
            self.assertEqual(parts[1]['material']['base'], [1, 1, 1, 1])
            self.assertTrue(parts[2]['material']['unlit'])
            self.assertEqual(parts[2]['material']['base'], [1, .25, .75, 1])
            self.assertEqual(parts[2]['material']['maps'], [1, 0, 0, 0])

            src = root/'flat'
            variant_project(src, False, selection='"Flat"')
            self.assertEqual(variant_export(src, root/'flat.axrom'), controls[False, 'Flat'])
            self.assertTrue(json.loads(subprocess.check_output(
                [DEVKIT, 'inspect', 'rom', root/'flat.axrom']))['meshes'][0]['material']['unlit'])

            src = root/'default'
            variant_project(src, False, selection=None)
            default = variant_export(src, root/'default.axrom')
            self.assertEqual(default, controls[False, 'default'])
            self.assertNotEqual(default, controls[False, 'Blue'])

            for form, packed in [('meshes', False), ('models', False), ('models', True)]:
                src = root/f'form-{form}-{packed}'
                variant_project(src, packed, form=form, selection='"Blue"')
                self.assertEqual(variant_export(src, root/f'form-{form}-{packed}.axrom'),
                                 controls[packed, 'Blue'])

            for packed in (False, True):
                src = root/f'dupe-{packed}'
                variant_project(src, packed, names=['Blue', 'Blue'], selection='"Blue"')
                path = root/f'dupe-{packed}.axrom'
                path.write_bytes(controls[packed, 'Blue'])
                self.assertEqual(variant_export(src, path, 'ambiguous'), controls[packed, 'Blue'])
                write_variant_manifest(src, 'mesh', packed, '1')
                self.assertEqual(variant_export(src, path), controls[packed, 'Blue'])
                write_variant_manifest(src, 'mesh', packed, '2')
                self.assertEqual(variant_export(src, path), controls[packed, 'Flat'])

            src = root/'manifest'
            variant_project(src, False, selection='"Blue"')
            prior = controls[False, 'Blue']
            out.write_bytes(prior)
            manifest = (src/'ax.toml').read_text()
            for selection, reason, field in [
                ('"Green"', 'variant "Green" is unknown', 'mesh.'),
                ('3', 'variant 3 is out of range', 'mesh.'),
                ('0', 'positive one-based integer', None),
                ('-1', 'positive one-based integer', None),
                ('1.5', 'variant selector must be an exact variant name or a positive one-based integer', None),
                ('true', 'variant selector must be an exact variant name or a positive one-based integer', None),
                ('["Blue"]', 'variant selector must be an exact variant name or a positive one-based integer', None),
                ('{name="Blue"}', 'variant selector must be an exact variant name or a positive one-based integer', None),
            ]:
                write_variant_manifest(src, 'mesh', False, selection)
                self.assertEqual(variant_export(src, out, reason, field), prior)
            (src/'ax.toml').write_text(manifest.replace('pickup = "Blue"', 'missing = "Blue"'))
            self.assertEqual(variant_export(src, out, 'unknown mesh or model ID', None), prior)
            (src/'ax.toml').write_text('material_variants = "Blue"\n' + manifest.split('[material_variants]')[0])
            self.assertEqual(variant_export(src, out, 'nonempty [material_variants] table', None), prior)
            (src/'ax.toml').write_text(manifest.split('[material_variants]')[0] + '[material_variants]\n')
            self.assertEqual(variant_export(src, out, 'nonempty [material_variants] table', None), prior)
            (src/'ax.toml').write_text(manifest)

            plain = root/'json-source'
            plain.mkdir()
            (plain/'mesh.json').write_bytes((PICKUP/'mesh.json').read_bytes())
            (plain/'main.luau').write_bytes((PICKUP/'main.luau').read_bytes())
            (plain/'ax.toml').write_text(manifest.replace('mesh_source="mesh.gltf"\n', ''))
            self.assertEqual(variant_export(plain, out, 'not a glTF or GLB source', None), prior)

            src = root/'invalid'
            good = variant_project(src, False, selection='"Blue"')
            good = json.loads(json.dumps(good))
            self.assertEqual(variant_export(src, out), prior)
            def primitive(doc, index=0):
                return doc['meshes'][0]['primitives'][index]
            def mapping(doc, index=0):
                return primitive(doc)['extensions'][VARIANTS]['mappings'][index]
            def reject(reason, mutate):
                bad = deepcopy(good)
                mutate(bad)
                write_variant_doc(src, False, bad)
                self.assertEqual(variant_export(src, out, reason), prior)
            reject('only allowed on the glTF root and mesh primitives',
                   lambda d: d['materials'][0].update(extensions={VARIANTS: {}}))
            reject('declare KHR_materials_variants in extensionsUsed',
                   lambda d: d['extensionsUsed'].remove(VARIANTS))
            def missing_used(doc):
                doc['extensionsUsed'].remove(VARIANTS)
                doc['extensionsRequired'] = [VARIANTS]
            reject('include KHR_materials_variants in extensionsUsed', missing_used)
            reject('requires a nonempty variants array',
                   lambda d: d['extensions'][VARIANTS].update(variants=[]))
            reject('variants', lambda d: d['extensions'][VARIANTS].pop('variants'))
            write_variant_manifest(src, 'mesh', False, None)
            reject('require a root KHR_materials_variants variants declaration',
                   lambda d: d.pop('extensions'))
            write_variant_manifest(src, 'mesh', False, '"Blue"')
            reject('mappings must not be empty',
                   lambda d: primitive(d)['extensions'][VARIANTS].update(mappings=[]))
            reject('mappings', lambda d: primitive(d)['extensions'][VARIANTS].pop('mappings'))
            reject('variants must not be empty', lambda d: mapping(d).update(variants=[]))
            reject('variants', lambda d: mapping(d).pop('variants'))
            reject('duplicate use of variant 0', lambda d: mapping(d, 1).update(variants=[0]))
            reject('duplicate use of variant 0', lambda d: mapping(d).update(variants=[0, 0]))
            reject('variant index 2 is out of range', lambda d: mapping(d).update(variants=[2]))
            reject('material index 3 is out of range', lambda d: mapping(d).update(material=3))
            reject('expected u32', lambda d: mapping(d).update(material=-1))
            reject('expected u32', lambda d: mapping(d).update(material=1.5))
            reject('expected u32', lambda d: mapping(d).update(variants=[-1]))
            reject('expected u32', lambda d: mapping(d).update(variants=['Blue']))
            reject('material', lambda d: mapping(d).pop('material'))
            reject('name', lambda d: d['extensions'][VARIANTS].update(variants=[{}]))
            reject('invalid primitive material index 3',
                   lambda d: primitive(d, 1).update(material=3))
            reject('material index 99 is out of range', lambda d: primitive(d, 2).update(
                extensions={VARIANTS: {'mappings': [dict(material=99, variants=[1])]}}))
            reject('duplicate use of variant 1', lambda d: primitive(d, 2).update(
                extensions={VARIANTS: {'mappings': [
                    dict(material=1, variants=[1]), dict(material=2, variants=[1])]}}))
            reject('remove unreferenced materials', lambda d: d['materials'].append(
                dict(deepcopy(d['materials'][0]), name='Orphan')))
            reject('remove unused textures, samplers and images', lambda d: d['textures'].append(
                dict(source=0, sampler=0)))

            absent = deepcopy(good)
            primitive(absent, 1).pop('material')
            write_variant_doc(src, False, absent)
            absent_rom = variant_export(src, out)
            self.assertNotEqual(absent_rom, prior)
            other = deepcopy(good)
            primitive(other, 1)['extensions'] = {VARIANTS: {'mappings': [
                dict(material=1, variants=[1])]}}
            write_variant_doc(src, False, other)
            self.assertEqual(variant_export(src, out), prior)
            write_variant_doc(src, False, good)
            self.assertEqual(variant_export(src, out), prior)

            # Alternate-only materials count as referenced while inactive, and
            # a single static primitive still selects the named finish.
            only = variant_project(root/'alt-only', False, selection=None)
            extra = deepcopy(only['materials'][0])
            extra['name'] = 'AltOnly'
            extra['pbrMetallicRoughness']['baseColorTexture'] = {'index': 5}
            only['materials'].append(extra)
            only['textures'].append(dict(source=0, sampler=0))
            only['extensions'][VARIANTS]['variants'].append({'name': 'Hidden'})
            only['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'].append(
                dict(material=3, variants=[2]))
            only_src = root/'alt-only'
            write_variant_doc(only_src, False, only)
            self.assertNotEqual(variant_export(only_src, out), prior)
            write_variant_manifest(only_src, 'mesh', False, '"Hidden"')
            variant_export(only_src, out)

            single = variant_project(root/'single', False, selection='"Blue"')
            single['meshes'][0]['primitives'] = single['meshes'][0]['primitives'][:1]
            single['materials'] = single['materials'][:2]
            single['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'] = [
                dict(material=1, variants=[0])]
            single['extensions'][VARIANTS]['variants'] = [{'name': 'Blue'}]
            single_src = root/'single'
            write_variant_doc(single_src, False, single)
            single_rom = variant_export(single_src, root/'single.axrom')
            plain = deepcopy(single)
            plain.pop('extensions')
            plain['extensionsUsed'] = [UV, UNLIT]
            plain['meshes'][0]['primitives'][0].pop('extensions')
            plain['meshes'][0]['primitives'][0]['material'] = 0
            plain['materials'] = [plain['materials'][1]]
            write_variant_doc(single_src, False, plain)
            write_variant_manifest(single_src, 'mesh', False, None)
            self.assertEqual(variant_export(single_src, root/'plain-single.axrom'), single_rom)

    def test_retained_model_variant_material_count(self):
        exe = DEVKIT
        def part(report):
            return report['meshes'][0] if 'meshes' in report else report['mesh']

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            def selected(name, selection):
                src = root/name
                variant_project(src, False, form='models', selection=selection, single=True)
                out = root/f'{name}.axrom'
                return src, out, variant_export(src, out)

            default_src, default_out, default = selected('m-default', None)
            blue_src, blue_out, blue = selected('m-blue', '"Blue"')
            _, index_out, index = selected('m-index', '1')
            _, flat_out, flat = selected('m-flat', '"Flat"')
            _, flat_index_out, flat_index = selected('m-flat-index', '2')
            self.assertEqual(blue, index)
            self.assertEqual(flat, flat_index)
            self.assertNotEqual(default, blue)
            self.assertNotEqual(default, flat)
            for path, slots, unlit in [
                (default_out, [1], False), (blue_out, [2], False), (index_out, [2], False),
                (flat_out, [3], True), (flat_index_out, [3], True),
            ]:
                report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', path]))
                asset = report['models']['assets']['pickup']
                self.assertEqual(asset['materials'], dict(names=['Base', 'Blue', 'Flat'], slots=slots))
                self.assertEqual(asset['count'], 1)
                self.assertEqual(part(report)['material'].get('unlit', False), unlit)
            report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', blue_out]))
            self.assertEqual(part(report)['material']['base'], [.25, .5, .75, .5])
            self.assertEqual(part(report)['material']['roughness'], .25)
            self.assertEqual(part(report)['material']['metallic'], .75)
            self.assertEqual(part(report)['material']['alpha_cutoff'], .25)
            report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', default_out]))
            self.assertEqual(part(report)['material']['base'], [1, 1, 1, 1])
            self.assertEqual(part(report)['material']['roughness'], 1)

            # One animated skin with two unnamed materials keeps its directory.
            skin_src = root/'skin'
            skin_doc = project(skin_src, False, animated=True)
            self.assertNotIn('name', skin_doc['materials'][0])
            alt = deepcopy(skin_doc['materials'][0])
            alt['pbrMetallicRoughness']['baseColorFactor'] = [.25, .5, .75, .5]
            skin_doc['materials'].append(alt)
            skin_doc['extensions'] = {VARIANTS: {'variants': [{'name': 'Alt'}]}}
            skin_doc['extensionsUsed'] = [VARIANTS]
            skin_doc['meshes'][0]['primitives'][0]['extensions'] = {
                VARIANTS: {'mappings': [dict(material=1, variants=[0])]}}
            write_variant_doc(skin_src, False, skin_doc)
            manifest = (skin_src/'ax.toml').read_text()
            (skin_src/'ax.toml').write_text(
                manifest + '\n[material_variants]\npickup = "Alt"\n', newline='\n')
            skin_out = root/'skin-alt.axrom'
            skin_alt = variant_export(skin_src, skin_out)
            report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', skin_out]))
            self.assertEqual(report['models']['assets']['pickup']['materials'],
                             dict(names=['', ''], slots=[2]))
            self.assertEqual(part(report)['material']['base'], [.25, .5, .75, .5])
            (skin_src/'ax.toml').write_text(manifest, newline='\n')
            skin_default_out = root/'skin-default.axrom'
            skin_default = variant_export(skin_src, skin_default_out)
            self.assertNotEqual(skin_alt, skin_default)
            report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', skin_default_out]))
            self.assertEqual(report['models']['assets']['pickup']['materials'],
                             dict(names=['', ''], slots=[1]))
            self.assertEqual(part(report)['material']['base'], [1, 1, 1, 1])

            # Corrupt the production model directory and check reader refusal.
            manifest_len, stored = struct.unpack_from('<II', blue, 8)
            start = 20 + manifest_len + stored
            self.assertEqual(struct.unpack_from('<5I', blue, start), (0, 0, 0, 0, 1))
            first_record = struct.unpack_from('<I', blue, start + 20)[0]
            at = start + 24 + first_record
            directory = bytearray(zstd.decompress(blue[at + 4:-32]))
            self.assertEqual(len(directory), struct.unpack_from('<I', blue, at)[0])
            self.assertEqual(struct.unpack_from('<I', directory, 0)[0], len(directory) - 4)
            count_at = 4 + 16 + 4
            count = struct.unpack_from('<I', directory, count_at)[0]
            self.assertEqual(count, 3)
            ends_at = count_at + 4
            names_len = struct.unpack_from('<I', directory, ends_at + (count - 1) * 4)[0]
            names_at = ends_at + 8 * count
            slots_at = names_at + names_len
            bad_path = root/'bad.axrom'
            def reject(data, reason):
                section = struct.pack('<I', len(data)) + frame(data)
                bad_path.write_bytes(blue[:at] + section + bytes.fromhex(digest(section)))
                r = subprocess.run([exe, 'inspect', 'rom', bad_path], capture_output=True, text=True, timeout=30)
                assert r.returncode == 1 and reason in r.stderr, (reason, r.returncode, r.stderr)
            zero = bytearray(directory)
            struct.pack_into('<I', zero, count_at, 0)
            reject(zero, 'invalid model material count')
            huge = bytearray(directory)
            struct.pack_into('<I', huge, count_at, 0xffffffff)
            reject(huge, 'invalid model material count')
            slot = bytearray(directory)
            struct.pack_into('<I', slot, slots_at, count + 1)
            reject(slot, 'unknown model material slot')
            reject(directory[:-8], 'truncated model record')
            truncated_names = bytearray(directory)
            struct.pack_into('<I', truncated_names, ends_at + (count - 1) * 4, 0x7fffffff)
            reject(truncated_names, 'truncated model record')
            utf8 = bytearray(directory)
            utf8[names_at] = 0xff
            reject(utf8, 'invalid UTF-8 in material name')
            order = bytearray(directory)
            order_at = ends_at + 4 * count
            first = struct.unpack_from('<I', directory, order_at)[0]
            second = struct.unpack_from('<I', directory, order_at + 4)[0]
            struct.pack_into('<I', order, order_at, second)
            struct.pack_into('<I', order, order_at + 4, first)
            reject(order, 'unsorted material name index')

            # A moved draw uses the active higher material slot by number.
            script = blue_src/'main.luau'
            script.write_bytes(script.read_bytes().replace(
                b'ax.mesh(0, 0, 0, nil)',
                b'ax.model("pickup", {1,0,0,0,1,0,0,0,1,0,0,0}, '
                b'{materials = {[2] = {emission_scale = 0}}})'))
            moved = variant_export(blue_src, root/'moved.axrom')
            play = root/'play'
            play.mkdir()
            (play/'game.axrom').write_bytes(moved)
            write_pickup_inputs(play)
            console = exe.with_name('ax-console' + SUFFIX)
            report = run_pickup(console, play, mode='draw', out='draw', cart='game')
            pickup_trace(report, digest(console.read_bytes()), digest(moved), mode='draw')

    def test_emissive_quad_material_alpha(self):
        exe = DEVKIT
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            def shade(mode, rgb, name):
                return dict(name=name, alphaMode=mode, emissiveFactor=[1, 1, 1],
                            emissiveTexture=dict(index=0),
                            pbrMetallicRoughness=dict(baseColorFactor=[*rgb, 1]))
            opaque = shade('OPAQUE', (1, .25, .25), 'Opaque')
            mask = shade('MASK', (.25, .25, 1), 'Masked')
            def single(name, material):
                src = root/name
                emissive_quads(src, [deepcopy(material)], [0])
                out = root/f'{name}.axrom'
                return out, variant_export(src, out)
            _, opaque_rom = single('opaque-control', opaque)
            opaque_rows = vertex_rows(opaque_rom, 1)[0]
            self.assertEqual([row[3] for row in opaque_rows], [65535] * 4)
            _, mask_rom = single('mask-control', mask)
            mask_rows = vertex_rows(mask_rom, 1)[0]
            self.assertEqual([row[3] for row in mask_rows], [0] * 4)
            for name, materials, assignments, variant in [
                ('ordinary-opaque-first', [opaque, mask], [0, 1], None),
                ('ordinary-mask-first', [mask, opaque], [1, 0], None),
                ('variant-opaque-first', [opaque, mask], [0, 0], ('Masked', 1)),
                ('variant-mask-first', [mask, opaque], [1, 1], ('Masked', 0)),
            ]:
                with self.subTest(name=name):
                    src = root/name
                    emissive_quads(src, [deepcopy(m) for m in materials], assignments, variant=variant)
                    out = root/f'{name}.axrom'
                    rom = variant_export(src, out)
                    left, right = vertex_rows(rom, 2)
                    self.assertEqual(left, opaque_rows)
                    self.assertEqual(right, mask_rows)
                    report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))
                    parts = report['meshes']
                    self.assertEqual(len(parts), 2)
                    self.assertNotIn('alpha_cutoff', parts[0]['material'])
                    self.assertEqual(parts[1]['material']['alpha_cutoff'], .5)
            src = root/'variant-default'
            emissive_quads(src, [deepcopy(opaque), deepcopy(mask)], [0, 0], variant=('Masked', 1))
            write_variant_manifest(src, 'mesh', False, None)
            default_rom = variant_export(src, root/'variant-default.axrom')
            left, right = vertex_rows(default_rom, 2)
            self.assertEqual(left, opaque_rows)
            self.assertEqual(right, opaque_rows)

    def test_material_variant_annotations(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for packed in (False, True):
                src = root/f'annot-{packed}'
                doc = variant_project(src, packed, form='models', selection='"Blue"', single=True)
                asset_dir = src/'pickup'
                control = variant_export(src, root/f'control-{packed}.axrom')
                for site in ('variant', 'mapping'):
                    annotated = deepcopy(doc)
                    if site == 'variant':
                        target = annotated['extensions'][VARIANTS]['variants'][0]
                    else:
                        target = annotated['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0]
                    target['extras'] = {'author': 'example', 'nested': {'tags': ['a', 'b'], 'n': 1}}
                    write_variant_doc(asset_dir, packed, annotated)
                    self.assertEqual(variant_export(src, root/f'{site}-{packed}.axrom'), control)
                both = deepcopy(doc)
                both['extensions'][VARIANTS]['variants'].append({'name': 'Other', 'extras': {'note': 'inactive'}})
                both['extensions'][VARIANTS]['variants'][0]['extras'] = {'author': 'example'}
                both['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0]['extras'] = {'author': 'example'}
                write_variant_doc(asset_dir, packed, both)
                self.assertEqual(variant_export(src, root/f'both-{packed}.axrom'), control)
                write_variant_doc(asset_dir, packed, doc)

                out = root/f'refuse-{packed}.axrom'
                def reject(reason, write_bad, recover=doc):
                    out.write_bytes(control)
                    write_bad()
                    self.assertEqual(variant_export(src, out, reason), control)
                    self.assertEqual(out.read_bytes(), control)
                    write_variant_doc(asset_dir, packed, recover)
                    self.assertEqual(variant_export(src, out), control)
                for site in ('variant', 'mapping'):
                    def unknown(site=site):
                        bad = deepcopy(doc)
                        target = (bad['extensions'][VARIANTS]['variants'][0] if site == 'variant' else
                                  bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0])
                        target['extras'] = {'author': 'example'}
                        target['unknownLabel'] = 'value'
                        write_variant_doc(asset_dir, packed, bad)
                    reject('unknownLabel', unknown)
                    def dotted(site=site):
                        bad = deepcopy(doc)
                        target = (bad['extensions'][VARIANTS]['variants'][0] if site == 'variant' else
                                  bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0])
                        target['extras'] = {'author': 'example'}
                        target['fake.extras'] = 'value'
                        write_variant_doc(asset_dir, packed, bad)
                    reject('fake.extras', dotted)
                    def malformed(site=site):
                        bad = deepcopy(doc)
                        if site == 'variant':
                            bad['extensions'][VARIANTS]['variants'][0]['extras'] = {'author': 'example'}
                            bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0]['material'] = 9
                        else:
                            mapping = bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0]
                            mapping['extras'] = {'author': 'example'}
                            mapping.pop('material')
                        write_variant_doc(asset_dir, packed, bad)
                    reject('material', malformed)
                for site, field in [('variant', 'variants'), ('mapping', 'mappings')]:
                    def wrapper(site=site, field=field):
                        bad = deepcopy(doc)
                        obj = (bad['extensions'][VARIANTS] if site == 'variant' else
                               bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS])
                        obj['extras'] = {'author': 'example'}
                        write_variant_doc(asset_dir, packed, bad)
                    reject('unsupported glTF field', wrapper)

            dup = root/'dup'
            dup_doc = variant_project(dup, False, form='models', selection='"Blue"', single=True)
            dup_dir = dup/'pickup'
            dup_control = variant_export(dup, root/'dup-control.axrom')
            out = root/'dup.axrom'
            for site in ('variant', 'mapping'):
                bad = deepcopy(dup_doc)
                target = (bad['extensions'][VARIANTS]['variants'][0] if site == 'variant' else
                          bad['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'][0])
                target['extras'] = {'author': 'DUP_MARKER'}
                text = json.dumps(bad, separators=(',', ':'))
                assert text.count('"DUP_MARKER"') == 1
                (dup_dir/'mesh.gltf').write_text(text.replace('"DUP_MARKER"', '"a","author":"b"'))
                out.write_bytes(dup_control)
                self.assertEqual(variant_export(dup, out, 'duplicate glTF field'), dup_control)
                self.assertEqual(out.read_bytes(), dup_control)
                write_variant_doc(dup_dir, False, dup_doc)
                self.assertEqual(variant_export(dup, out), dup_control)

    def test_inactive_material_profile_and_effective_uvs(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            src = root/'uv'
            doc = variant_project(src, False, selection='"Blue"', single=True)
            flat = doc['materials'][2]
            for key in ('baseColorTexture', 'metallicRoughnessTexture'):
                flat['pbrMetallicRoughness'][key]['texCoord'] = 1
            write_variant_doc(src, False, doc)
            blue_out = root/'blue.axrom'
            blue = variant_export(src, blue_out)
            write_variant_manifest(src, 'mesh', False, '"Flat"')
            flat_out = root/'flat.axrom'
            flat_out.write_bytes(blue)
            self.assertEqual(variant_export(src, flat_out, 'missing TEXCOORD_1'), blue)
            write_variant_manifest(src, 'mesh', False, '"Blue"')
            self.assertEqual(variant_export(src, flat_out), blue)
            write_variant_manifest(src, 'mesh', False, None)
            default = variant_export(src, root/'default.axrom')
            self.assertNotEqual(default, blue)

            hidden = deepcopy(doc)
            hidden['extensions'][VARIANTS]['variants'].append({'name': 'Base'})
            hidden['meshes'][0]['primitives'][0]['extensions'][VARIANTS]['mappings'].append(
                dict(material=0, variants=[2]))
            hidden['meshes'][0]['primitives'][0]['material'] = 2
            write_variant_doc(src, False, hidden)
            write_variant_manifest(src, 'mesh', False, '"Blue"')
            hidden_blue_out = root/'hidden-blue.axrom'
            hidden_blue = variant_export(src, hidden_blue_out)
            self.assertEqual(hidden_blue, blue)
            write_variant_manifest(src, 'mesh', False, None)
            hidden_out = root/'hidden-default.axrom'
            hidden_out.write_bytes(hidden_blue)
            self.assertEqual(variant_export(src, hidden_out, 'missing TEXCOORD_1'), hidden_blue)
            write_variant_manifest(src, 'mesh', False, '"Blue"')
            self.assertEqual(variant_export(src, hidden_out), hidden_blue)

            invalid = deepcopy(hidden)
            invalid['materials'][2]['pbrMetallicRoughness']['roughnessFactor'] = 2
            write_variant_doc(src, False, invalid)
            hidden_out.write_bytes(hidden_blue)
            self.assertEqual(variant_export(src, hidden_out, 'roughnessFactor'), hidden_blue)
            write_variant_doc(src, False, hidden)
            self.assertEqual(variant_export(src, hidden_out), hidden_blue)

    def test_portable(self):
        exe = DEVKIT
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
                    self.reject_bad_png(exe,source,out,rom)
                else:
                    self.refusals(exe, source, out, rom)
                self.assertEqual(export(exe, source, out), rom)
                play = root/f'play-{packed}'
                play.mkdir()
                out.rename(play/'game.axrom')
                write_pickup_inputs(play)
                console = exe.with_name('ax-console'+SUFFIX)
                report = run_pickup(console, play, mode='draw', out='draw')
                pickup_trace(report, digest(console.read_bytes()), ROM, mode='draw')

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
        # Interleave NORMAL and TANGENT with the same direction and sign.
        # Optional accessor bounds do not change the rendered data.
        path = source/'mesh.bin'
        buffer = path.read_bytes()
        data = bytearray(buffer)
        views, accessors = doc['bufferViews'], doc['accessors']
        n, t = views[1]['byteOffset'], views[3]['byteOffset']
        views[1].update(byteOffset=len(data), byteStride=28, byteLength=28*8)
        accessors[1].update(min=[0,.6,.8], max=[0,.6,.8])
        accessors[3].update(bufferView=1, byteOffset=12)
        for i in range(8):
            data += buffer[n+12*i:n+12*i+12] + buffer[t+16*i:t+16*i+16]
        doc['buffers'][0]['byteLength'] = len(data)
        path.write_bytes(data)
        asset.write_bytes(json.dumps(doc).encode())
        self.assertEqual(export(exe, source, out), rom)
        asset.write_bytes(original)
        doc = json.loads(original)
        # Source skew and length disappear on projection. A parallel tangent
        # has no direction on the surface and a zero sign has no handedness.
        data = bytearray(buffer)
        for skew in (.000034, .000124, .0002):
            struct.pack_into('<4f', data, t, 1.0002, .6*skew, .8*skew, -1)
            path.write_bytes(data)
            self.assertEqual(export(exe, source, out), rom)
        for tangent in [(0,.6,.8,-1), (0,-.6,-.8,-1), (1,0,0,0)]:
            struct.pack_into('<4f', data, t, *tangent)
            path.write_bytes(data)
            reject('vertex 0: expected nonparallel NORMAL and TANGENT')
        # Independently normalizing this exactly opposite pair introduces a tiny cross product.
        struct.pack_into('<3f', data, n, 9,4,7)
        struct.pack_into('<4f', data, t, -63,-28,-49,-1)
        path.write_bytes(data)
        reject('vertex 0: expected nonparallel NORMAL and TANGENT')
        struct.pack_into('<3f', data, n, 0,0,0)
        path.write_bytes(data)
        reject('vertex 0: cannot normalize NORMAL')
        path.write_bytes(buffer)
        doc['materials'][0]['emissiveFactor'] = [112/255]*3
        asset.write_bytes(json.dumps(doc).encode())
        scaled = export(exe, source, out)
        manifest, script = struct.unpack_from('<II', scaled, 8)
        body = zstd.decompress(scaled[20+manifest+script+63:-32])
        self.assertEqual(body[177:189], struct.pack('<3f', *([112/255]*3)))
        self.assertEqual(body[-61:-48:4], bytes([153,240,128,192]))
        self.assertEqual(body[-16:], b''.join(bytes((*c[:3], 255)) for c in EMIT))
        asset.write_bytes(original)
        self.assertEqual(export(exe, source, out), rom)
        # Two primitives can share the same five source maps, accessors and
        # baked layers. A fault in the second must leave the good pair intact.
        doc = json.loads(original)
        parts = doc['meshes'][0]['primitives']
        parts.append(dict(parts[0]))
        asset.write_bytes(json.dumps(doc).encode())
        subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        pair = out.read_bytes()
        report = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))
        self.assertEqual(report['models']['assets']['pickup']['count'], 2)
        first, second = report['meshes']
        self.assertEqual(first['images']['rgba8_bytes'], 64)
        self.assertEqual(second['material_source'], 1)
        self.assertEqual(first['material'], second['material'])
        del parts[1]['indices']
        asset.write_bytes(json.dumps(doc).encode())
        self.assertEqual(export(exe, source, out, 'missing indices'), pair)
        parts[1]['indices'] = parts[0]['indices']
        # The first primitive owns the images, even when its material comes
        # last in the glTF list and differs from the other finish.
        finish = json.loads(original)['materials'][0]
        finish['doubleSided'] = True
        finish['pbrMetallicRoughness'].update(roughnessFactor=.125, metallicFactor=.25)
        doc['materials'].append(finish)
        parts[0]['material'] = 1
        asset.write_bytes(json.dumps(doc).encode())
        r = subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        self.assertIn(b'planned_gpu=1184', r.stdout)  # two 560-byte parts and one 64-byte array
        first, second = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))['meshes']
        self.assertEqual(second['layer_source'], 1)
        self.assertNotIn('material_source', second)
        self.assertEqual(first['material'], dict(second['material'], double_sided=True,
                                                roughness=.125, metallic=.25))
        self.assertEqual(first['decoded'] - second['decoded'], 12 + 64)
        # Different strengths still share all images. Preserve both factors.
        finish['emissiveFactor'] = [112/255]*3
        asset.write_bytes(json.dumps(doc).encode())
        r = subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        self.assertIn(b'planned_gpu=1184', r.stdout)
        first, second = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))['meshes']
        self.assertEqual(second['layer_source'], 1)
        self.assertEqual(first['decoded'] - second['decoded'], 12 + 64)
        self.assertAlmostEqual(first['material']['emissive'][0], 112/255)
        self.assertEqual(second['material']['emissive'], [1,1,1])
        # NormalTangentTest uses linear magnification with nearest at a distance.
        doc['samplers'][0].update(magFilter=9729, minFilter=9986)
        asset.write_bytes(json.dumps(doc).encode())
        subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        first, second = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))['meshes']
        self.assertEqual(second['layer_source'], 1)
        for part in (first, second):
            self.assertTrue(part['material']['linear'])
            self.assertFalse(part['material']['min_linear'])
        # Only the borrower moves its paint and AO. Its selected UV set
        # overrides the fallback index. The two finishes still share pixels.
        uv = 'KHR_texture_transform'
        doc['extensionsUsed'] = doc['extensionsRequired'] = [uv]
        borrower = doc['materials'][0]
        borrower['pbrMetallicRoughness']['baseColorTexture'].update(texCoord=1,
            extensions={uv:dict(texCoord=0, rotation=.25, scale=[-1,1])})
        borrower['occlusionTexture']['extensions'] = {uv:dict(offset=[.5,0])}
        asset.write_bytes(json.dumps(doc).encode())
        r = subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        self.assertIn(b'planned_gpu=1472', r.stdout)
        first, second = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))['meshes']
        self.assertNotIn('uv', first['material'])
        self.assertEqual(second['layer_source'], 1)
        base, mr, _, _, _, ao, _, _ = second['material']['uv']
        self.assertEqual(base, dict(offset=[0,0], rotation=.25, scale=[-1,1]))
        self.assertEqual(mr['offset'], [0,0])
        self.assertEqual(ao['offset'], [.5,0])
        # Removing the normal from the second finish must preserve its UVs
        # and borrow just the three remaining slots, including emission at 4.
        del borrower['normalTexture']
        asset.write_bytes(json.dumps(doc).encode())
        r = subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        self.assertIn(b'planned_gpu=1472', r.stdout)
        self.assertIn(b'images=64', r.stdout)
        a, b = json.loads(subprocess.check_output([exe, 'inspect', 'rom', out]))['meshes']
        self.assertEqual(a, first)
        self.assertEqual(b['images']['rgba8_bytes'], 0)
        self.assertEqual(b['images']['layer_sources'], [[1,1],[1,2],[1,4]])
        self.assertEqual(b['material']['uv'], second['material']['uv'])
        asset.write_bytes(original)
        self.assertEqual(export(exe, source, out), rom)
        for reason, mutate in [
            ('EXT_missing', lambda d: d.update(extensionsRequired=['EXT_missing'])),
            ('incompatible UVs', lambda d: d['materials'][0]['occlusionTexture'].update(texCoord=1)),
            ('sampler', lambda d: d['samplers'][0].update(wrapT=33071)),
            ('sampler', lambda d: d['textures'][2].pop('sampler')),
            ('sampler', lambda d: d['samplers'][0].update(minFilter=9727)),
            ('declare KHR_texture_transform', lambda d: d['materials'][0]['normalTexture'].update(
                extensions={'KHR_texture_transform': dict(scale=[2,1])})),
            ('"KHR_materials_volume" on material 0 "Glass"',
             lambda d: d['materials'][0].update(name='Glass', extensions={'KHR_materials_volume': {}})),
            ('image URI', lambda d: d['images'][0].update(uri='../image0.png')),
            ('image URI', lambda d: d['images'][0].update(uri='%2e%2e/image0.png')),
            ('image URI', lambda d: d['images'][0].update(uri='%2e%2e%5cimage0.png')),
            ('image URI', lambda d: d['images'][0].update(uri='COM1.png')),
            ('missing TEXCOORD_0', lambda d: d['meshes'][0]['primitives'][0]['attributes'].pop('TEXCOORD_0')),
            ('roughnessFactor', lambda d: d['materials'][0]['pbrMetallicRoughness'].update(roughnessFactor=2)),
            ('image reference', lambda d: d['textures'][2].update(source=99)),
            ('emissiveFactor', lambda d: d['materials'][0].update(emissiveFactor=[1.5]*3)),
            ('TEXCOORD_0: accessor count exceeds bufferView', lambda d: d['accessors'][2].update(count=2**64-1)),
            ('distinct', lambda d: d['meshes'][0]['primitives'][0]['attributes'].update(NORMAL=0)),
            ('attribute', lambda d: d['meshes'][0]['primitives'][0]['attributes'].update(TEXCOORD_00=2)),
        ]:
            doc = json.loads(original)
            mutate(doc)
            asset.write_bytes(json.dumps(doc).encode())
            reject(reason)
        # A driver can flush even representable subnormal cutoffs to zero.
        # Only an actual zero should make a transparent face solid.
        masked = json.loads(original)
        masked['materials'][0].update(alphaMode='MASK', alphaCutoff='cutoff')
        for token in (b'-0.1', b'1e-39', b'1e-60', b'-1e-400', b'null'):
            asset.write_bytes(json.dumps(masked).encode().replace(b'"cutoff"', token))
            reject('no nulls' if token == b'null' else 'alphaCutoff')
        asset.write_bytes(json.dumps(masked).encode().replace(b'"cutoff"', b'0e-400'))
        subprocess.run([exe, 'export', source, out], check=True, capture_output=True)
        asset.write_bytes(original)
        self.assertEqual(export(exe, source, out), rom)
        valid_png = png(BASE)
        stream = valid_png[41:-16]
        note = chunk(b'tEXt', b'cycles.ViewLayer.samples\0' + b'1024')
        compressed = chunk(b'zTXt', b'Description\0\0' + zlib.compress(b'paint'))
        label = chunk(b'iTXt', b'Label\0\0\0en\0\0Wet paint')
        path = source/'image0.png'
        saved = path.read_bytes()
        stamp = chunk(b'tIME', struct.pack('>H5B', 2024, 11, 4, 6, 2, 0))
        path.write_bytes(saved[:33]+note+note+chunk(b'axPr', b'art')+saved[33:-12]+stamp+compressed+label+saved[-12:])
        self.assertEqual(export(exe, source, out), rom)
        path.write_bytes(saved)
        interrupted = chunk(b'IDAT', stream[:1])+note+chunk(b'IDAT', stream[1:])
        bad_crc = note[:-1]+bytes([note[-1]^1])
        def idat(data):
            return valid_png[:33]+chunk(b'IDAT', data)+valid_png[-12:]
        for i, blob, reason in [
            (0, idat(stream[:-1]), 'zlib'), (0, idat(stream+b'\0'), 'zlib'),
            (0, valid_png[:33]+interrupted+valid_png[-12:], 'tEXt interrupts consecutive IDAT'),
            (0, valid_png[:33]+bad_crc+valid_png[33:], 'bad PNG CRC in tEXt'),
            (0, valid_png[:33]+chunk(b'tRNS', bytes(6))+valid_png[33:], 'PNG chunk tRNS'),
            (0, valid_png[:33]+chunk(b'acTL', bytes(8))+valid_png[33:], 'PNG chunk acTL'),
            (0, valid_png[:33]+chunk(b'ABCD', b'art')+valid_png[33:], 'PNG chunk ABCD'),
            # Neither declared grid matches the four compressed pixels.
            (0, png(BASE, (1024,1024)), 'zlib'), (0, png(BASE, (4096,4096)), 'zlib'),
            (3, png(AO, (1,4)), 'zlib'), (0, png(BASE, (2**32-1,2**32-1)), 'oversized'),
            (0, png(BASE, (1,1)), 'zlib'), (0, png(BASE)[:-1], 'truncated'),
            (0, png(None, filtered=b'\5'+bytes(17)), 'row filter'),
            (0, png(BASE)+b'junk', 'IEND'),
            (4, png(EMIT, (1,4)), 'zlib'),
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
        # One byte above the old combined source ceiling is still read
        # as a PNG. Its content must fail without replacing the good ROM.
        with path.open('wb') as f:
            f.truncate((128 << 20) + 1)
        reject('PNG signature')
        outside.replace(path)


def shade(i, side, edited, fault='', pose='bind'):
    # Evaluate the two independent sRGB images in linear light.
    rgba = (214,37,83,128) if edited and i == 2 else BASE[i]
    base = [linear(c/255) for c in rgba[:3]]
    alpha = rgba[3]/255
    x,y,z = (2*c/255-1 for c in NORMAL[:3])
    if fault == 'invert-y':
        y = -y
    if fault == 'invert-x':
        x = -x
    length = math.hypot(x,y,z)
    # Slide doubles Z at midpoint: inverse transpose halves the normal's Z.
    ny,nz = (.6,.4) if pose == 'slide' and fault != 'bind-normal' else (.6,.8)
    yz = length*math.hypot(ny,nz)
    n = (side*x/length, (ny*z-nz*y)/yz, (nz*z+ny*y)/yz)
    if pose == 'turn' and fault != 'bind-normal':
        n = (-n[1],n[0],n[2])
    rough, metal = MR[i][1]/255, MR[i][2]/255
    if fault == 'swap-gb':
        rough, metal = metal, rough
    if fault == 'ao-as-roughness':
        rough = AO[i][0]/255
    material = (base,rough,metal,1)
    sun = brdf(n, 0, material, toward=(2,6,4))
    fill = brdf(n, 0, material, toward=(-4,2,-.5), radiance=(.68,.76,.9))
    ao = 1 if fault == 'ignore-ao' else AO[i][0]/255
    indirect = [ao*a*c*(1-metal)*(1-(.04*(1-metal)+metal*c))
                for a,c in zip((.10,.12,.15),base)]
    lit = [s+f+a for s,f,a in zip(sun, fill, indirect)]
    emission = [linear(c/255) for c in EMIT[i][:3]]
    if fault == 'drop-emission':
        emission = [0]*3
    if fault == 'opacity-as-mask':
        emission = [c*alpha for c in base]
    if fault == 'ignore-opacity':
        alpha = 1
    return tuple((d+e)*alpha+c*(1-alpha) for d,e,c in zip(lit,emission,CLEAR))+(alpha,)


def oracle(root, w, h, edited, *, animated=False, tick=0):
    span, tile = w//2, h//8
    hdr = bytearray(struct.pack('<4e', *CLEAR)*(w*h))
    faults = 'invert-x invert-y swap-gb ao-as-roughness ignore-ao drop-emission opacity-as-mask ignore-opacity'.split()
    if animated:
        faults.append('bind-normal')
    witnesses = {}
    for seat in range(2):
        pose = ('turn' if seat != tick else 'slide') if animated else 'bind'
        # Half child weight × (-.25 - .125 inverse bind offset); or +.25 and a quarter turn.
        cx = span//2 + {'slide': -3*h//32, 'turn': h//8, 'bind': 0}[pose]
        cy = seat*h+h//2
        for col,pixel in enumerate((0,1,1,0)):
            for row in range(2):
                i,side = pixel+2*row, 1 if col<2 else -1
                right = shade(i,side,edited,pose=pose)
                dx,dy = tile//4,tile//2
                x,y = col*dx,row*dy
                if pose == 'turn':
                    x,y,dx,dy = y,tile-x-dx,dy,dx
                x += cx-tile//2
                y += cy-tile//2
                offset = (y*span+x)*8
                for fault in faults:
                    wrong = shade(i,side,edited,fault,pose)
                    gap = math.dist(right,wrong)
                    key = fault+'-'+pose if fault == 'bind-normal' else fault
                    if not close(wrong,right) and gap > witnesses.get(key,(0,))[0]:
                        witnesses[key] = gap,offset,wrong
                line = struct.pack('<4e', *right)*dx
                for j in range(dy):
                    start = offset+j*span*8
                    hdr[start:start+len(line)] = line
    if animated:
        faults.remove('bind-normal')
        faults.extend(['bind-normal-slide','bind-normal-turn'])
    assert set(witnesses) == set(faults), witnesses.keys()
    bgra = display_frame(root,w,h,tick,hdr)
    print('frozen', w,h,edited,digest(hdr),digest(bgra),list(witnesses),flush=True)
    return w,h,tick,hdr,bgra,witnesses,[0,0,0,0,2]


def cutout_cells(root, console, exporter):
    # The two seats select different alphas from the same sheet. The light
    # projection is identical, but the shadow map cannot be reused.
    source = root/'cards'
    doc = project(source, False)
    doc['materials'][0].update(alphaMode='MASK', alphaCutoff=.75)
    script = source/'main.luau'
    draw = '''ax.light("directional", {toward={0,0,1}, shadows=true})
        local cell = {ax.view().slot-1, 0, 1, 1}
        ax.mesh(0, 0, 0, nil, {source=cell})
        cell[1] = 0'''
    script.write_text(script.read_text().replace('ax.mesh(0, 0, 0, nil)',draw))
    write_pickup_inputs(root)
    for sampler in (9728,9729):
        doc['samplers'] = [dict(minFilter=sampler, magFilter=sampler)]
        (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
        subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
        name = 'cells-'+str(sampler)
        report = run_pickup(console,root,mode='check-texture',out=name,backend='Vulkan')
        assert len(report['artifacts']) == 2*len(SIZES)
        for item in report['artifacts']:
            frame = item['frame']
            assert frame['shadows']['passes'] == 2
            w,h = frame['size']
            raw = (root/name/item['path']).read_bytes()
            # Slot 1 is empty. The whole slot-2 card survives the cutout.
            clear = raw[:4]
            for y in range(h):
                row = raw[y*w*4:(y+1)*w*4]
                assert row[:w*2] == clear*(w//2)
            assert sum(raw[i:i+4] != clear for i in range(0,len(raw),4)) == (h//8)**2

    # Sharing a layer with base color still makes five assigned texture slots.
    glass = 'KHR_materials_transmission'
    doc['extensionsUsed'] = [glass]
    (source/'image2.png').write_bytes(png([(128,128,255,255)]*4))
    doc['materials'][0]['extensions'] = {glass:dict(transmissionFactor=1, transmissionTexture=dict(index=0))}
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
    report = run_pickup(console,root,mode='check-texture',out='shared',backend='Vulkan')
    assert len(report['artifacts']) == 2*len(SIZES)
    for item in report['artifacts']:
        frame = item['frame']
        assert frame['draws_by_map_count'] == [0,0,0,0,0,2], frame['draws_by_map_count']

    # Seven assigned maps can share four layers. Check appearance as
    # well as the assignment count after the CPU image storage is gone.
    spec = 'KHR_materials_specular'
    doc['extensionsUsed'].append(spec)
    doc['materials'][0]['extensions'][spec] = dict(
        specularColorTexture=dict(index=0), specularTexture=dict(index=0), specularFactor=.5)
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
    coated = run_pickup(console,root,mode='check-texture',out='coated',backend='Vulkan')
    assert coated['graphics']['image_bytes'] == report['graphics']['image_bytes'] == 4*16
    for old,new in zip(report['artifacts'],coated['artifacts'],strict=True):
        assert new['frame']['draws_by_map_count'] == [0,0,0,0,0,0,0,2]
        assert old['frame']['hdr']['sha256'] != new['frame']['hdr']['sha256']

    # Neither a white specular map on partly metallic paint nor an
    # extreme scale on a flat normal may change the original lighting.
    (source/'white.png').write_bytes(png([(255,255,255,255)]*4))
    doc['images'].append(dict(uri='white.png'))
    doc['textures'].append(dict(source=5, sampler=0))
    doc['materials'][0]['extensions'][spec] = dict(
        specularColorTexture=dict(index=5), specularTexture=dict(index=5))
    doc['materials'][0]['normalTexture']['scale'] = 1e25
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
    neutral = run_pickup(console,root,mode='check-texture',out='neutral',backend='Vulkan')
    for old,new in zip(report['artifacts'],neutral['artifacts'],strict=True):
        assert old['frame']['hdr']['sha256'] == new['frame']['hdr']['sha256']

    # Same white flare, behind cyan glass for seat one and in front for seat two.
    for key in ('samplers', 'textures', 'images'):
        del doc[key]
    pane = {glass:dict(transmissionFactor=1)}
    doc['materials'] = [dict(pbrMetallicRoughness=dict(baseColorFactor=[0,1,1,1],metallicFactor=0),
                             extensions=pane)]
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    script.write_text(script.read_text().replace(draw, '''ax.light("ambient",{intensity=0})
        ax.camera("orthographic",{0,0,4},{0,0,0},2,.1,10)
        ax.mesh(0,0,0,nil)
        local z = if ax.view().slot == 1 then -.5 else .5
        ax.mesh(0,0,z,{base=0,emission={2,2,2},blend="additive"})'''))
    subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
    report = run_pickup(console,root,mode='check-texture',out='glass',backend='Vulkan')
    assert len(report['artifacts']) == 2*len(SIZES)
    for item in report['artifacts']:
        frame = item['frame']
        assert frame['transmission']['instances'] == [1,1] and frame['mesh_passes'] == 4
        w,h = frame['size']
        raw = (root/'glass'/item['path']).read_bytes()
        for x in (w//4, 3*w//4):
            b,g,r = struct.unpack_from('3B', raw, 4*(w*(h//2)+x))
            assert min(b,g) > 180 and (r == 0 if x < w//2 else r > 180), (b,g,r)

    # A nonreflecting cyan pane blocks red and transmits green and blue.
    # Only the second camera has fog. Its off-axis pane is 2 m down a
    # parallel ray (25% fog), and the white wall behind is at 4 m (75%).
    # On the next tick isolate a single surface. Its distance must survive
    # a far plane so distant that (1/far) squared underflows.
    pane[spec] = dict(specularFactor=0)
    (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
    draw = '''local v = ax.view()
        local single = v.sample.score[1] > 0
        local fog = if v.slot == 2 then {color=0xff8000,start=1,finish=5} else nil
        ax.camera("orthographic",{0,0,2},{0,0,0},2,.1,if single then 4e20 else 10,fog)
        ax.light("ambient",{intensity=0})
        if single then
            ax.mesh(.75,0,0,{base=0,emission={0,0,2}})
        else
            ax.mesh(.75,0,-2,{base=0,emission={2,2,2}})
            ax.mesh(.75,0,0,nil)
        end
        ax.sprite(1,1,1,1,1,0,0,8,8,0xff00ffff)'''
    script.write_text(pickup_source(PICKUP/'main.luau', DRAW.replace('ax.mesh(0, 0, 0, nil)',draw)))
    subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
    report = run_pickup(console,root,mode='check-texture',out='fog',backend='Vulkan')
    assert len(report['artifacts']) == 2*len(SIZES)
    assert [v['fixed'] for v in report['limits']['draw_breakdown']] == [27,30]
    for item in report['artifacts']:
        frame = item['frame']
        w,h = frame['size']
        hdr = (root/'fog'/frame['hdr']['path']).read_bytes()
        raw = (root/'fog'/item['path']).read_bytes()
        centers = [(0,2,2,1),(.25,.5+.75*128/255,.5,1)] if frame['tick'] == 0 else [
            (0,0,2,1),(.25,32/255,1.5,1)]
        x = w//4 + 3*h//8
        for seat,expected in enumerate(centers):
            rgba = struct.unpack_from('<4e',hdr,8*((seat*h+h//2)*(w//2)+x))
            assert close(rgba,expected), (seat,rgba,expected)
            assert raw[2*w*seat:2*w*seat+4] == bytes((255,0,255,255))

    # Vertex alpha is one throughout the angled card. A cutoff of exactly
    # one must keep the same pixels as a lower threshold.
    source = root/'angled'
    doc = project(source, False)
    (source/'image0.png').write_bytes(png([(255,255,255,255)]*4))
    script = source/'main.luau'
    draw = '''ax.camera("perspective", {0,1,0}, {0,1,-1}, 1,.03,12)
        ax.light("ambient", {intensity=.5})
        ax.mesh("pickup", {1.1,0,.75,0,1.3,0,0,0,1,0,1,-.9})'''
    script.write_text(script.read_text().replace('ax.mesh(0, 0, 0, nil)',draw))
    for cutoff in (.5,1):
        doc['materials'][0].update(alphaMode='MASK', alphaCutoff=cutoff)
        (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
        subprocess.run([exporter,'export',source,root/'game.axrom'],check=True)
        name = f'angled-{cutoff}'
        report = run_pickup(console,root,mode='check-texture',out=name,backend='Vulkan')
        assert len(report['artifacts']) == 2*len(SIZES)
        shots = []
        for item in report['artifacts']:
            raw = (root/name/item['path']).read_bytes()
            w,h = item['frame']['size']
            for x in (w//4, 3*w//4):
                offset = 4*(w*(h//2)+x)
                assert raw[offset:offset+4] != raw[:4]
            shots.append(digest(raw))
        if cutoff == .5:
            reference = shots
        else:
            assert shots == reference


def capture(root, animated=False):
    if not __debug__:
        raise RuntimeError('enable assertions')
    root.mkdir()
    console, exporter = release_pair()
    binary = digest(console.read_bytes())
    print('console',binary,'exporter',digest(exporter.read_bytes()),'oracle',digest(Path(__file__).read_bytes()))
    cases = {}
    for edited in (False,True):
        folder = root/('edit' if edited else 'original')
        folder.mkdir()
        cases[edited] = [oracle(folder,w,h,edited,animated=animated,tick=t) for w,h in SIZES for t in (0,1)]
        (folder/'controls.json').write_text(json.dumps([c[5] for c in cases[edited]]))
    for packed in (False,True):
        for edited in (False,True):
            label = ('glb' if packed else 'gltf')+('-edited' if edited else '')
            source,play = root/(label+'-project'),root/label
            project(source,packed,edited,animated=animated)
            out = root/'build.axrom'
            data = export(exporter,source,out,animated=animated)
            assert data == export(exporter,source,out,animated=animated)
            decoded(data,edited,animated=animated)
            rom = digest(data)
            if animated:
                assert rom == (SKIN_EDIT if edited else SKIN_ROM)
            else:
                assert (rom == ROM) != edited
            if packed:
                assert data == (root/label.replace('glb','gltf')/'game.axrom').read_bytes()
            play.mkdir()
            out.rename(play/'game.axrom')
            write_pickup_inputs(play)
            trace = None
            for mode in ('run','draw','check-texture'):
                result = run_pickup(console,play,mode=mode,out=mode,backend='Vulkan')
                trace = pickup_trace(result, binary, rom, mode=mode, baseline=trace)
            frames = verify(play/mode,result,cases[edited],'Vulkan',False,True,imported=True,animated=animated)
            if not edited and not packed:
                # Swap the occlusion columns and shift that map back by
                # half a repeat. The original HDR oracle still applies, even
                # though metallic and roughness occupy the same uploaded layer.
                doc = json.loads((source/'mesh.gltf').read_bytes())
                uv = 'KHR_texture_transform'
                doc['extensionsUsed'] = [uv]
                doc['materials'][0]['occlusionTexture']['extensions'] = {uv:dict(offset=[.5,0])}
                (source/'image3.png').write_bytes(png([AO[i ^ 1] for i in range(4)]))
                # Flip tangent XY twice. The stored image and scale both
                # matter to reconstruct the original rigid and skinned light.
                doc['materials'][0]['normalTexture']['scale'] = -1
                x,y,z,a = NORMAL
                (source/'image2.png').write_bytes(png([(255-x,255-y,z,a)]*4))
                (source/'mesh.gltf').write_bytes(json.dumps(doc).encode())
                subprocess.run([exporter,'export',source,out],check=True)
                shifted = root/'shifted'
                shifted.mkdir()
                out.rename(shifted/'game.axrom')
                write_pickup_inputs(shifted)
                check = run_pickup(console,shifted,mode=mode,out=mode,backend='Vulkan')
                assert verify(shifted/mode,check,cases[False],'Vulkan',False,True,
                              imported=True,animated=animated,transformed=True) == frames
            if animated:
                # Each seat actually draws the opposite clip on the next tick.
                # The two projected squares must have disjoint coverage in both views.
                for i,(hdr,_) in enumerate(frames):
                    w,h,_,wrong = cases[edited][i^1][:4]
                    for offset in (0,w*h*4):
                        def footprint(data):
                            return {p for p in range(offset,offset+w*h*4,8) if data[p:p+8] != data[:8]}
                        a,b = footprint(hdr),footprint(wrong)
                        assert len(a) == len(b) == (h//8)**2 and a.isdisjoint(b)
                print(label,'opposite clip rejected in both views')
            if not edited:
                original = frames
                original_trace = trace
            else:
                assert trace == original_trace
                for before,after,a,b in zip(original,frames,cases[False],cases[True],strict=True):
                    for old,new,left,right,stride in zip(before,after,a[3:5],b[3:5],(8,4),strict=True):
                        def changes(first,second):
                            return {i for i in range(0,len(first),stride) if first[i:i+stride]!=second[i:i+stride]}
                        expected = changes(left,right)
                        assert expected and changes(old,new) == expected
                print(label,'exact edit footprint and unchanged references passed')
    if not animated:
        cutout_cells(root,console,exporter)


if __name__ == '__main__':
    if len(sys.argv) < 2 or sys.argv[2:] not in ([], ['--skin']):
        raise SystemExit('usage: test_gltf_material.py NEW_DIRECTORY [--skin]')
    capture(Path(sys.argv[1]), animated=sys.argv[2:] == ['--skin'])
