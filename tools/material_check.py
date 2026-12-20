"""pickup-material-v1. Freeze binary64 predictions and fault witnesses before opening a device."""
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess
import sys

from pickup_support import digest, pickup_trace, release_pair, run_pickup, write_pickup_inputs
from render_support import BASE, CLEAR, EMISSIVE, NORMAL, ORM, SIZES, TINT, WHITE, brdf, close, display_frame, linear, mesh, verify


def swatches(slot, tick, mapped, pixel, side, fault=''):
    def shade(rgba=WHITE, packed=WHITE, normal=False, tint=False, warm=False, opacity=1,
              rough=.8, metal=0, spec=1, strength=0, ao=1, emitter=False):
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
        r,g,b = [linear(v/255) if fault == 'gamma-'+c else v/255 for c,v in zip('rgb',packed)]
        light = rgb
        if emitter:
            light = [v/255 if fault == 'linear-emissive' else linear(v/255) for v in EMISSIVE[:3]]
            if fault == 'paint-light':
                light = [x*y for x,y in zip(light,rgb)]
            if fault == 'emissive-alpha':
                light = [x*EMISSIVE[3]/255 for x in light]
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
                      c*strength*(ao*r if fault == 'ao-emission' else 1))*a + background*(1-a)
                     for d,c,background in zip(direct,light,CLEAR)) + (a,)
    colors = [shade(), shade(metal=1), shade(spec=slot), shade(strength=2), shade(opacity=.5), shade(tint=True)]
    if mapped:
        base = BASE[pixel]
        ao, rough, metal = [(48,255,255,255), (255,144,255,255), (255,255,96,255)]
        colors += [shade(), shade(base), shade(base,tint=True), shade(base,tint=True,opacity=.5,warm=True),
                   shade(), shade(normal=True), shade(packed=ao,strength=2), shade(packed=ao,ao=0,strength=2),
                   shade(packed=rough,rough=.75), shade(), shade(packed=metal,metal=1), shade(emitter=True,strength=2),
                   shade(WHITE,ORM,emitter=True,metal=.6,strength=2,spec=slot), shade(base,ORM,emitter=True,metal=.6,strength=2,spec=slot),
                   shade(base,ORM,True,True,True,.75,emitter=True,metal=.6,strength=2,spec=slot), CLEAR, shade(metal=1), (0,1,1,1),
                   shade(base if fault == 'whole-sheet' else BASE[2*slot]),
                   shade(base,strength=1 if tick else 3), shade(base if tick else WHITE,strength=1), shade(base,strength=1)]
        # Each half-opacity layer reflects the same direct light on black
        # paint. The middle layer adds a spark without obscuring the rear.
        reflected = brdf((0,.6,.8), 0, ((0,0,0),.8,0,1))
        def over(background, emission, coverage=.5):
            return tuple((e+d)*.5 + b*(1-coverage) for e,d,b in zip(emission,reflected,background))
        green = (0,1,0)
        blue = green if fault == 'lost-rear' else over(green, (0,0,1))
        spark = over(blue, (1,.5,.25), .5 if fault == 'dimmed-by-spark' else 0)
        colors.append(over(spark, (1,0,0)) + (.5,))
    return colors


def oracle(root, w, h, tick, mapped):
    span, tile = w//2, h//8
    hdr = bytearray(struct.pack('<4e', *CLEAR)*(w*h))
    faults = 'linear-base gamma-alpha no-tint no-vertex-alpha gamma-g gamma-b linear-emissive paint-light emissive-alpha no-normal gamma-normal no-sign no-mirror ao-direct ao-emission fixed-specular'.split()
    faults += ['lost-rear', 'dimmed-by-spark', 'whole-sheet']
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
                    x = (i%6-2.5)*.375 if i < 24 else (i-26)*.375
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
                        for name,i in [('factor-leak',25),('texture-leak',26)]:
                            assert not close(correct[i],correct[27])
                            witnesses[name] = 1,offsets[27],correct[i]
    if mapped:
        assert set(faults) <= witnesses.keys(), witnesses.keys()
    bgra = display_frame(root, w, h, tick, hdr)
    # Only the last tile overlaps. Its four draws read no maps.
    counts = [0]*6
    if mapped:
        counts += [3,1,1,1,1,1, 1,1,1,1,1,1, 2,3,4,0,1, 1,1,1,1, 0,0,0]
    histogram = [2*counts.count(i) for i in range(5)]
    print(w,tick,'reject',list(witnesses),'draws',histogram,'logical loads',2*sum(counts)*tile**2,flush=True)
    return (w,h,tick,hdr,bgra,witnesses,histogram)


def main(root):
    if not __debug__:
        raise RuntimeError('enable assertions')
    root.mkdir()
    console, exporter = release_pair()
    binary = digest(console.read_bytes())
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
            export('outside',entry.replace('view.slot-1, 1, 1','view.slot, 1, 1'),geometry)
            large = mesh()
            large['surface']['images'] = dict(size=[1,4096], layers=[[WHITE]*4096]*33)
            export('pressure',entry,large)
        export('game',entry,geometry)
        shutil.rmtree(source)
        rom = digest((play/'game.axrom').read_bytes())
        print(name,rom,flush=True)
        write_pickup_inputs(play)
        if mapped:
            for bad in ('invalid','outside'):
                r = run_pickup(console, play, mode='check-texture', out=bad, backend='Vulkan', cart=bad, code=4)
                assert r['phase'] == 'draw' and r['artifacts'] == [] and 'graphics' not in r
            # The padded upload is larger than the entire temporary pool.
            # The same retained array must span submissions and still fit.
            r = run_pickup(console, play, mode='check-texture', out='pressure', backend='Vulkan', cart='pressure')
            pickup_trace(r, binary, digest((play/'pressure.axrom').read_bytes()), mode='check-texture')
            g = r['graphics']
            assert g['image_uploads'] == 1 and g['image_staging'] == 33 << 20
            assert g['image_bytes'] == 33*4096*4 and g['unloaded']['temporary']['peak'] <= 32 << 20
            assert all(pool['live'] == 0 for pool in g['unloaded'].values())
            assert len(r['artifacts']) == len(cases[name])
            for i, frame in enumerate(r['artifacts']):
                assert frame['complete'] and frame['frame']['mesh_upload'] == (i == 0)
        for mode,backend in [('run',''),('draw','')] + [(m,b) for b in ('Vulkan','Dx12') for m in ('check-texture','check-window')]:
            out = backend+mode
            r = run_pickup(console, play, mode=mode, out=out, backend=backend)
            trace = pickup_trace(r, binary, rom, mode=mode)
            if mode == 'run':
                baseline = trace
            assert trace == baseline, out
            if backend:
                verify(play/out,r,cases[name],backend,mode=='check-window',mapped)
    print('pickup-material-v1 PASS')


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve())
