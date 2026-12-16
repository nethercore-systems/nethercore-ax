"""pickup-material-v1. Freeze binary64 predictions and fault witnesses before opening a device."""
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess
import sys

from direct_check import brdf, close
from mesh_check import SIZES, compare, digest, display, pickup_trace, run_pickup, write_pickup_inputs

CLEAR = (.024, .031, .044, 1)
TINT = (.8, .5, .25, .625)
WHITE = (255, 255, 255, 255)
FLAT = (128, 128, 255, 255)
BASE = [(8, 128, 220, 153), (232, 96, 64, 240), (120, 210, 56, 128), (160, 64, 230, 192)]
NORMAL = (184, 192, 224, 255)
ORME = (48, 144, 96, 112)
LAYERS = [[WHITE]*4, [FLAT]*4, BASE, [NORMAL]*4] + [
    [tuple(v if i == j else 255 for i, v in enumerate(ORME))]*4 for j in range(4)
] + [[ORME]*4]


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


def swatches(slot, tick, mapped, pixel, side, fault=''):
    def shade(rgba=WHITE, packed=WHITE, normal=False, tint=False, warm=False, opacity=1,
              rough=.8, metal=0, spec=1, strength=0, ao=1):
        rgb = [(v/255 if fault == 'linear-base' else linear(v/255)) for v in rgba[:3]]
        a = rgba[3]/255
        if fault == 'gamma-alpha':
            a = linear(a)
        if tint and mapped:
            if fault != 'no-tint':
                rgb = [x*y for x,y in zip(rgb,TINT)]
            if fault != 'no-vertex-alpha':
                a *= TINT[3]
        if warm:
            rgb = [x*y for x,y in zip(rgb,(.8,.4,.2))]
        a *= opacity
        if not a:
            return CLEAR
        r,g,b,e = [linear(v/255) if fault == 'gamma-'+c else v/255 for c,v in zip('rgba',packed)]
        n = (0,.6,.8)
        if normal and fault != 'no-normal':
            x,y,z = [2*(linear(v/255) if fault == 'gamma-normal' else v/255)-1 for v in NORMAL[:3]]
            if fault == 'no-sign' and side == 1:
                y = -y
            if fault == 'no-mirror':
                x *= side
            length = math.hypot(x,y,z)
            n = (side*x/length, (.6*z-.8*y)/length, (.8*z+.6*y)/length)
        direct = brdf(n, 0, (rgb,rough*g,metal*b,spec), fault)
        # There is no incident indirect diffuse yet. AO must not darken either term.
        return tuple((d*(ao*r if fault == 'ao-direct' else 1) +
                      c*e*strength*(ao*r if fault == 'ao-emission' else 1))*a + background*(1-a)
                     for d,c,background in zip(direct,rgb,CLEAR)) + (a,)
    colors = [shade(), shade(metal=1), shade(spec=slot), shade(strength=2), shade(opacity=.5), shade(tint=True)]
    if mapped:
        base = BASE[pixel]
        ao, rough, metal, mask = [(48,255,255,255), (255,144,255,255), (255,255,96,255), (255,255,255,112)]
        colors += [shade(), shade(base), shade(base,tint=True), shade(base,tint=True,opacity=.5,warm=True),
                   shade(), shade(normal=True), shade(packed=ao,strength=2), shade(packed=ao,ao=0,strength=2),
                   shade(packed=rough,rough=.75), shade(), shade(packed=metal,metal=1), shade(packed=mask,strength=2),
                   shade(WHITE,ORME,metal=.6,strength=2,spec=slot), shade(base,ORME,metal=.6,strength=2,spec=slot),
                   shade(base,ORME,True,True,True,.75,metal=.6,strength=2,spec=slot), CLEAR, shade(metal=1), (0,1,1,1),
                   shade(base,strength=1 if tick else 3), shade(base if tick else WHITE,strength=1), shade(base,strength=1)]
    return colors


def oracle(root, w, h, tick, mapped):
    span, tile = w//2, h//8
    hdr = bytearray(struct.pack('<4e', *CLEAR)*(w*h))
    faults = 'linear-base gamma-alpha no-tint no-vertex-alpha gamma-g gamma-b gamma-a no-normal gamma-normal no-sign no-mirror ao-direct ao-emission fixed-specular'.split()
    witnesses = {}
    for slot in range(2):
        for side in (1,-1):
            for pixel in range(4):
                correct = swatches(slot,tick,mapped,pixel,side)
                col, row = pixel%2, pixel//2
                if side < 0:
                    col = 3-col
                offsets = []
                for i, color in enumerate(correct):
                    x = (i%6-2.5)*.375 if i < 24 else (i-25)*.375
                    left = int(span/2+x*h/2)-tile//2+col*tile//4
                    top = slot*h+int((.25+i//6*.375)*h/2)-tile//2+row*tile//2
                    at = (top*span+left)*8
                    offsets.append(at)
                    line = struct.pack('<4e', *color)*(tile//4)
                    for y in range(tile//2):
                        hdr[at:at+len(line)] = line
                        at += span*8
                if mapped:
                    for fault in faults:
                        for offset, right, wrong in zip(offsets,correct,swatches(slot,tick,mapped,pixel,side,fault)):
                            gap = math.dist(right,wrong)
                            if not close(wrong,right) and gap > witnesses.get(fault,(0,))[0]:
                                witnesses[fault] = gap,offset,wrong
                    if tick == 0:
                        for name,i in [('factor-leak',24),('texture-leak',25)]:
                            assert not close(correct[i],correct[26])
                            witnesses[name] = 1,offsets[26],correct[i]
    if mapped:
        assert set(faults) <= witnesses.keys(), witnesses.keys()
    bgra = display_frame(root, w, h, tick, hdr)
    # Each nonoverlapping tile covers exactly tile² samples, no hidden fragments.
    counts = [0]*6
    if mapped:
        counts += [3,1,1,1,1,1, 1,1,1,1,1,1, 1,2,3,0,1, 1,1,1]
    histogram = [2*counts.count(i) for i in range(4)]
    print(w,tick,'reject',list(witnesses),'draws',histogram,'logical loads',2*sum(counts)*tile**2,flush=True)
    return (w,h,tick,hdr,bgra,witnesses,histogram)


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


def verify(folder, report, cases, backend, window, mapped, *, imported=False, animated=False):
    g = report['graphics']
    print(folder.name, {k:g[k] for k in ('adapter','backend','driver','driver_info','mesh_bytes','image_bytes','image_staging','upload_charges','unloaded')})
    assert g['backend'] == backend and g['format'] == 'Bgra8UnormSrgb'
    assert g['hdr'] == 'Rgba16Float' and g['depth'] == 'Depth24Plus' and g['samples'] == 1
    assert not window or g['resize_ack']
    assert g['mesh_uploads'] == 1 and g['mesh_bytes'] == 8*(96 if animated else 64)+12*4
    layers = 3 if imported else 9 if mapped else 0
    assert g['image_bytes'] == layers*16 and g['image_staging'] == layers*2*256
    assert g['upload_charges']['planned_graphics']['live'] == g['mesh_bytes']+g['image_bytes']
    assert g['upload_charges']['temporary']['live'] >= g['mesh_bytes']+g['image_staging']
    assert all(p['live'] == 0 for p in g['unloaded'].values())
    images = []
    for i,(item,case) in enumerate(zip(report['artifacts'], cases*(2 if window else 1),strict=True)):
        w,h,tick,hdr,bgra,witnesses,histogram = case
        f = item['frame']
        assert f['size'] == [w,h] and f['tick'] == tick and f['submission'] == i+1 and item['complete']
        assert f['presented'] == (window and i < len(cases)) and f['mesh_upload'] == (i == 0)
        assert f['draws_by_map_count'] == histogram and f['standard_draws'] == sum(histogram)
        assert f['palette_bytes'] == (256 if animated else 0)
        assert f['instances'] == (2 if imported else 54 if mapped else 12) and f['frame_upload_bytes'] == 192+100*f['instances']+f['palette_bytes']
        assert f['views'] == f['indexed_draws'] == 2 and f['bind_groups'] == 4 and f['hdr']['stride'] == w*4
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
        # The mapped run has one discarded (zero-alpha, no maps) square per seat.
        visible = f['instances'] - (2 if mapped and not imported else 0)
        assert covered == visible*(h//8)**2
        loads = (covered//visible)*sum(n*draws for n,draws in enumerate(f['draws_by_map_count']))
        print(i+1,w,tick,'covered/loads, HDR bad/max ratio, display max, submit/gpu ns',covered,loads,bad,round(worst,5),error['maximum'],f['submit_ns'],f['gpu_ns'],flush=True)
        assert bad == error['bad_channels'] == 0, error
        for fault,(_,offset,wrong) in witnesses.items():
            assert not close(struct.unpack_from('<4e',data,offset),wrong), fault
        if i >= len(cases):
            original,surface = images[i-len(cases)]
            assert data == original and not compare(raw,surface,w)['bad_channels']
        images.append((data,raw))
    return images


def main(root):
    if not __debug__:
        raise RuntimeError('enable assertions')
    root.mkdir()
    player = Path('target/release/ax-console'+('.exe' if sys.platform == 'win32' else '')).resolve()
    exporter = player.with_name('ax-devkit'+player.suffix)
    binary = digest(player.read_bytes())
    print('Console',binary,'oracle',digest(Path(__file__).read_bytes()))
    cases = {}
    for name in ('constant','mapped'):
        play = root/name
        play.mkdir()
        cases[name] = [oracle(play,w,h,t,name=='mapped') for w,h in SIZES for t in (0,1)]
    for name in ('constant','mapped'):
        mapped = name == 'mapped'
        play, source = root/name, root/'source'
        source.mkdir()
        pickup = Path('examples/pickup')
        shutil.copy(pickup/'ax.toml',source)
        geometry = mesh()
        draw = (pickup/'material.luau').read_text()
        if not mapped:
            del geometry['surface']['images'], geometry['surface']['colors']
            draw = draw.replace('local mapped = true','local mapped = false')
        entry = (pickup/'main.luau').read_text().split('    draw = function()')[0]+draw
        entry = 'local function pickup()\n'+entry+'''
end
local cart = pickup()
local update,n = cart.update,0
cart.update = function()
    update()
    n += 1
    local s = cart.sample
    assert(s.pickup == 0 and s.x[1] == n-2 and s.x[2] == 2-n)
    assert(s.score[1] == n-1 and s.score[2] == 0)
end
return cart
'''
        def export(label, text, asset):
            (source/'main.luau').write_text(text, newline='\n')
            (source/'mesh.json').write_text(json.dumps(asset))
            subprocess.run([exporter,'export','source','build.axrom'],cwd=root,check=True,timeout=30)
            (root/'build.axrom').rename(play/(label+'.axrom'))
        if mapped:
            export('invalid',entry.replace('normal=4','normal=10'),geometry)
            large = mesh()
            large['surface']['images'] = dict(size=[1,4096], layers=[[WHITE]*4096]*33)
            export('pressure',entry,large)
        export('game',entry,geometry)
        shutil.rmtree(source)
        rom = digest((play/'game.axrom').read_bytes())
        print(name,rom,flush=True)
        write_pickup_inputs(play)
        if mapped:
            for cart,code,phase in [('invalid',4,'draw'),('pressure',6,'presentation')]:
                r = run_pickup(player, play, mode='check-texture', out=cart, backend='Vulkan', cart=cart, code=code)
                assert r['phase'] == phase and r['artifacts'] == [] and 'graphics' not in r
                assert cart != 'pressure' or r['reason'] == 'mesh_staging'
        for mode,backend in [('run',''),('draw','')] + [(m,b) for b in ('Vulkan','Dx12') for m in ('check-texture','check-window')]:
            out = backend+mode
            r = run_pickup(player, play, mode=mode, out=out, backend=backend)
            trace = pickup_trace(r, binary, rom, mode=mode)
            if mode == 'run':
                baseline = trace
            assert trace == baseline, out
            if backend:
                verify(play/out,r,cases[name],backend,mode=='check-window',mapped)
    print('pickup-material-v1 PASS')


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve())
