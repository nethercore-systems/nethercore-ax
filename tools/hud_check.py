"""Offscreen split-view HUD edge checks. Run from the checkout with a fresh directory."""
import json
import os

import subprocess
import sys
from pathlib import Path

from mesh_check import SESSION, SIZES, compare, digest, display


# Invert pixel centers with a common denominator of twice the view width.
# Both logical grids fit by width at both output sizes.
def glyph(width, height, grid, left, clip):
    span = width // 2
    d = 2 * span
    w, h = grid
    l, t, r, b = clip
    clear = bytes([*map(display, (.024, .031, .044)), 255])
    black = bytes([0, 0, 0, 255])
    white = bytes([255] * 4)
    result = bytearray()
    for y in range(height):
        v = (2*y + 1 - height)*w + span*h
        row = (v - 12*d) // (2*d)
        line = bytearray()
        for x in range(span):
            u = (2*x + 1)*w
            col = (u - left*d) // (2*d)
            ink = 0 <= row < 5 and 0 <= col < 3 and (row % 2 == 0 or col != 1)
            if ink and l*d <= u < r*d and t*d <= v < b*d:
                line.extend(white)
            else:
                line.extend(black if 0 <= v < h*d else clear)
        result.extend(line * 2)
    return bytes(result)


def stripe(width, height, end, transition):
    white, gray = bytes([255]*4), bytes([128, 128, 128, 255])
    black = bytes([0, 0, 0, 255])
    line = white*transition + gray*(end-transition) + black*(width//2-end)
    return line*2*64 + black*width*(height-64)


def main(root):
    if not __debug__:
        raise RuntimeError('enable Python assertions')
    root.mkdir()
    player = (Path(os.environ.get('CARGO_TARGET_DIR', 'target')) / 'release' / ('ax-console' + ('.exe' if sys.platform == 'win32' else ''))).resolve()
    exporter = player.with_name('ax-devkit' + player.suffix)
    binary = digest(player.read_bytes())
    print('Console', binary, 'exporter', digest(exporter.read_bytes()))
    failures = []

    def check(name, draw, reference):
        path = root / name
        source = path / 'source'
        source.mkdir(parents=True)
        config = Path('examples/pickup/ax.toml').read_text().replace('mesh = "pickup"\n', '')
        (source / 'ax.toml').write_text(config)
        (source / 'main.luau').write_text('local function noop() end\nreturn {init=noop,update=noop,draw=function()\n'
                                          + draw + '\nend}\n')
        (path / 'session.json').write_text(json.dumps(SESSION))
        subprocess.run([exporter, 'export', 'source', 'hud.axrom'], cwd=path, check=True, timeout=30)
        subprocess.run([player, 'check-texture', 'hud.axrom', '--session', 'session.json', '--ticks', '1',
                        '--neutral', '--out', 'frames'], cwd=path, check=True, timeout=45)
        frames = path / 'frames'
        report = json.loads((frames / 'report.json').read_bytes())
        assert report['exit'] == 0 and not report['partial']
        assert report['identity']['player_sha256'] == binary
        assert report['identity']['rom_sha256'] == digest((path / 'hud.axrom').read_bytes())
        assert report['graphics']['format'] == 'Bgra8UnormSrgb'
        assert report['graphics']['mesh_uploads'] == report['graphics']['mesh_bytes'] == 0
        assert all(pool['live'] == 0 for pool in report['graphics']['unloaded'].values())
        assert {p.name for p in frames.glob('*.raw')} == {'frame-1.raw', 'frame-2.raw'}
        for n, (a, (w, h)) in enumerate(zip(report['artifacts'], SIZES, strict=True), 1):
            assert a['complete'] and a['frame']['size'] == [w, h] and a['frame']['views'] == 2
            assert a['path'] == f'frame-{n}.raw'
            data = bytearray((frames / a['path']).read_bytes())
            assert digest(data) == a['sha256'] and len(data) == w*h*4
            data[0::4], data[2::4] = data[2::4], data[0::4]
            expected = reference(w, h)
            (path / f'expected-{w}.rgba').write_bytes(expected)
            result = compare(data, expected, w)
            print(name, w, a['sha256'], result)
            if result['bad_channels']:
                failures.append((name, w, result['bad_channels']))

    black = 'ax.sprite(1,1,1,1,1,0,0,896,320,255)\n'
    for name, w, x, clip in [('bottom13', 448, 16, (0, 0, 448, 13)),
                             ('bottom14', 448, 16, (0, 0, 448, 14)),
                             ('top13', 448, 16, (0, 13, 448, 103)),
                             ('right21', 896, 20, (0, 0, 21, 103)),
                             ('left21', 896, 20, (21, 0, 896, 103))]:
        draw = f'ax.canvas({w},103)\n' + black + f'ax.text(1,"8",{x},12,4294967295,{{{",".join(map(str, clip))}}})'
        check(name, draw, lambda width, height: glyph(width, height, (w, 103), x, clip))
    for name, x, width, transition in [('wide', -999999900, 2000000000, 100), ('ordinary', 0, 200, 100),
                                       ('shifted', -999999901, 2000000000, 99)]:
        check(name, black + f'ax.sprite(1,1,1,2,1,{x},0,{width},64,4294967295)',
              lambda w, h: stripe(w, h, min(w//2, x+width), transition))
    assert not failures, failures


if __name__ == '__main__':
    main(Path(sys.argv[1]))
