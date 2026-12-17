"""Shared pickup inputs, cartridge preparation and Console receipts."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys

SESSION = dict(version=1, mode='pickup-duel', player_count=2, slots=[1, 2], teams=[1, 2],
               seed=2, params={'spawn_distance': 2}, starting_saves=[None, None])
MOVE_SCHEMA = '{"version":1,"actions":[{"name":"move","kind":"button"}]}'
BOTH = b''.join(struct.pack('<QQQ20x', 1, p == 'P', 0) for p in 'PPHH')


def release_pair():
    suffix = '.exe' if sys.platform == 'win32' else ''
    release = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve() / 'release'
    return release / ('ax-console' + suffix), release / ('ax-devkit' + suffix)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_pickup_inputs(play):
    (play / 'session.json').write_text(json.dumps(SESSION))
    (play / 'move.json').write_text(MOVE_SCHEMA)
    (play / 'both.bin').write_bytes(BOTH)


def run_pickup(console, play, *, mode, out, backend='', cart='game', code=0):
    result = subprocess.run([console, mode, cart + '.axrom', '--session', 'session.json', '--ticks', '2',
                             '--input-schema', 'move.json', '--inputs', 'both.bin', '--out', out],
                            cwd=play, timeout=45, env=dict(os.environ, WGPU_BACKEND=backend.lower()) if backend else None)
    report = json.loads((play / out / 'report.json').read_bytes())
    assert report['exit'] == result.returncode == code, (out, report.get('reason'))
    return report


def pickup_trace(report, binary, rom, *, mode):
    assert report['exit'] == 0 and not report['partial'] and report['last_confirmed'] == 1 and report['forward'] == 2
    identity = report['identity']
    if mode in ('run', 'draw'):
        expected = ['cpu_game', 'draw_rects'] if mode == 'draw' else ['cpu_game']
        assert identity['required'] == identity['effective'] == expected, (mode, 'capabilities')
        if mode == 'draw':
            views = report.get('views')
            assert isinstance(views, list) and len(views) == SESSION['player_count'], (mode, 'views')
            for view in views:
                assert isinstance(view, dict) and type(view.get('slot')) is int, (mode, 'slot')
                assert isinstance(view.get('rects'), list), (mode, 'rects')
            assert [view['slot'] for view in views] == SESSION['slots'], (mode, 'slots')
        else:
            assert 'views' not in report, (mode, 'views')
    assert identity['player_sha256'] == binary, 'player_sha256'
    assert identity['rom_sha256'] == rom, 'rom_sha256'
    assert identity['inputs_sha256'] == digest(BOTH), 'inputs_sha256'
    result = report['result']
    assert result['tick'] == 1 and result['outcome']['values'] == {'1': 1, '2': 0}
    return result, identity['context_sha256'], identity['rules_sha256'], identity['mesh']


def pack_pickup(source, expected_size=84):
    path = source / 'mesh.gltf'
    doc = json.loads(path.read_bytes())
    uri = doc['buffers'][0].pop('uri')
    assert uri == 'mesh.bin'
    text = json.dumps(doc, separators=(',', ':')).encode()
    text += b' ' * (-len(text) % 4)
    data = (source / 'mesh.bin').read_bytes()
    assert len(data) == doc['buffers'][0]['byteLength'] == expected_size
    data += b'\0' * (-len(data) % 4)
    header = struct.pack('<4s3I4s', b'glTF', 2, 28 + len(text) + len(data), len(text), b'JSON')
    (source / 'mesh.glb').write_bytes(header + text + struct.pack('<I4s', len(data), b'BIN\0') + data)
    path.unlink()
    (source / 'mesh.bin').unlink()


def recording(segments):
    data = bytearray()
    previous = 0
    for ticks, seats in segments:
        for _ in range(ticks):
            for seat in (1, 2):
                down, was = bool(seats & seat), bool(previous & seat)
                data.extend(struct.pack('<QQQ20x', down, down and not was, was and not down))
            previous = seats
    return data
