"""Compare #335's fixed production observations, never VM images or build IDs."""
import json
import re
import sys
from copy import deepcopy
from pathlib import Path


RUNS = ('straight', 'frequent', 'corrected')
IDENTITY = ('rom', 'session', 'seed', 'inputs')
CASES = ('no_draw', 'cold', 'allocated', 'changed_input', 'changed_seed', 'fault', 'prediction', 'work')
CHANNELS = ('slot', 'rects', 'meshes', 'canvas', 'hud', 'bytes', 'tags')


def same(field, left, right):
    # Python equality alone would accept true for 1 and 0.0 for 0.
    if json.dumps(left, sort_keys=True) != json.dumps(right, sort_keys=True):
        raise ValueError(f'{field}: {left} != {right}')


def score(tick, one, two):
    return {'tick': tick, 'outcome': {'kind': 'scores', 'teams': False,
                                     'values': {'1': one, '2': two}}}


def integers(at, values, count):
    if not isinstance(values, list) or len(values) != count or any(type(v) is not int for v in values):
        raise ValueError(f'{at}: expected {count} integer components')


def draw_channels(at, draw, slot):
    if not isinstance(draw, dict):
        raise ValueError(f'{at} channels: missing draw')
    for field in CHANNELS:
        if field not in draw:
            raise ValueError(f'{at} {field}: missing channel')
    same(at + ' channels', sorted(draw), sorted(CHANNELS))
    same(at + ' slot', draw['slot'], slot)  # spectator prediction has no seat
    for field, count in (('canvas', 2), ('bytes', 4), ('tags', 11)):
        integers(f'{at} {field}', draw[field], count)
    for field, count in (('rects', 13), ('meshes', 1), ('hud', 4)):
        if not isinstance(draw[field], list) or len(draw[field]) != count:
            raise ValueError(f'{at} {field}: expected {count} entries')
    for i, rect in enumerate(draw['rects']):
        integers(f'{at} rects[{i}]', rect, 5)
    mesh = draw['meshes'][0]
    if not isinstance(mesh, dict):
        raise ValueError(f'{at} meshes: missing command')
    same(at + ' meshes fields', sorted(mesh), ['clip', 'offset', 'rgb', 'seconds', 'standard', 'surface'])
    for field in ('offset', 'standard'):
        integers(f'{at} meshes {field}', mesh[field], 3)
    for field in ('clip', 'rgb', 'seconds'):
        if field == 'seconds' and mesh[field] is None:
            continue
        if type(mesh[field]) is not int:
            raise ValueError(f'{at} meshes {field}: expected integer')
    surface = mesh['surface']
    if not isinstance(surface, list) or len(surface) != 6:
        raise ValueError(f'{at} meshes surface: expected four factors, maps and emissive RGB')
    integers(at + ' meshes surface', surface[:4], 4)
    integers(at + ' meshes surface maps', surface[4], 4)
    integers(at + ' meshes surface emissive', surface[5], 3)

    # This entry emits one sprite then three glyphs, including U+0000.
    for i, quad in enumerate(draw['hud']):
        where = f'{at} hud[{i}]'
        if not isinstance(quad, list) or len(quad) != 4:
            raise ValueError(f'{where}: expected image, destination, color and clip')
        image, dst, rgba, clip = quad
        if not isinstance(image, list) or len(image) != 3 or type(image[1]) is not int:
            raise ValueError(f'{where} image: expected kind, handle and source')
        same(where + ' image kind', image[0], 'sprite' if i == 0 else 'glyph')
        if i == 0:
            integers(where + ' image source', image[2], 4)
        elif type(image[2]) is not int:
            raise ValueError(f'{where} image glyph: expected code point')
        integers(where + ' destination', dst, 4)
        if type(rgba) is not int:
            raise ValueError(f'{where} color: expected integer')
        integers(where + ' clip', clip, 4)


def validate_header(trace):
    same('cases', sorted(trace), sorted((*IDENTITY, *CASES, *RUNS, 'build')))
    same('seed', trace['seed'], 7)
    for key in ('rom', 'session', 'inputs'):
        digest(key, trace[key])
    if not isinstance(trace['build'], dict):
        raise ValueError('build: missing receipt')
    for key in ('console', 'devkit', 'test'):
        digest('build ' + key, trace['build'].get(key))


def digest(field, value):
    if not isinstance(value, str) or not re.fullmatch('[0-9a-f]{64}', value):
        raise ValueError(f'{field}: missing receipt digest')


def confirmed(trace, name, tick):
    at = f'{name} tick {tick}'
    rows = trace[name]
    if not isinstance(rows, list) or tick >= len(rows) or not isinstance(rows[tick], dict):
        raise ValueError(f'{at} row: missing')
    row = rows[tick]
    for key in ('tick', 'result', 'draw'):
        if key not in row:
            raise ValueError(f'{at} {key}: missing')
    same(at + ' tick', row['tick'], tick)
    same(at + ' fields', sorted(row), ['draw', 'result', 'tick'])
    same(at + ' result', row['result'], trace['no_draw'] if tick >= 2 else None)
    draw_channels(at, row['draw'], 1)
    return row['draw']


def compare(a, b):
    for trace in (a, b):
        validate_header(trace)
    for key in IDENTITY:
        same(key, a[key], b[key])
    for tick in range(4):
        if tick == 1:
            for trace in (a, b):
                changed, fault = trace['changed_input'], trace['fault']
                if not isinstance(changed, list) or len(changed) != 2:
                    raise ValueError('changed_input tick 1 result: incomplete control')
                same('changed_input tick 1 result', changed[1], score(1, 33, 121159))
                digest('changed_input tick 1 inputs', changed[0])
                if changed[0] == trace['inputs']:
                    raise ValueError('changed_input tick 1 inputs: unchanged')
                if not isinstance(fault, list) or len(fault) != 4:
                    raise ValueError('fault tick 1: incomplete control')
                same('fault tick 1 class/phase', fault[:3], [1, 'guest_error', 'update'])
                digest('fault tick 1 inputs', fault[3])
                draw_channels('prediction tick 1', trace['prediction'], None)
            same('changed_input tick 1 inputs', a['changed_input'][0], b['changed_input'][0])
            same('fault tick 1 inputs', a['fault'][3], b['fault'][3])
            for field in CHANNELS:
                same('prediction tick 1 ' + field, a['prediction'][field], b['prediction'][field])
        if tick == 2:
            for trace in (a, b):
                same('no_draw tick 2 result', trace['no_draw'], score(2, 320, 149480))
                same('changed_seed tick 2 result', trace['changed_seed'], [2, score(2, 320, 152980)])
        expected = None
        for name in RUNS:
            for trace in (a, b):
                draw = confirmed(trace, name, tick)
                if expected is None:
                    expected = draw
                    continue
                for field in CHANNELS:
                    same(f'{name} tick {tick} {field}', expected[field], draw[field])
    for trace in (a, b):
        rects = trace['straight'][3]['draw']['rects']
        same('cold tick 3 rects', trace['cold'], [{'slot': s, 'rects': rects} for s in (1, 2)])
        allocated = trace['allocated']
        if not isinstance(allocated, list) or len(allocated) != 2:
            raise ValueError('allocated tick 3 views: incomplete control')
        digest('allocated tick 3 rom', allocated[0])
        if allocated[0] == trace['rom']:
            raise ValueError('allocated tick 3 rom: unchanged')
        same('allocated tick 3 views', allocated[1], trace['cold'])
        same('work', trace['work'], dict(restores=9, resimulated=8, max_depth=1, stalls=2))
    same('allocated tick 3 rom', a['allocated'][0], b['allocated'][0])
    for trace in (a, b):
        for name in RUNS:
            same(f'{name} tick 4 unexpected row count', len(trace[name]), 4)


def reject(a, b, field):
    try:
        compare(a, b)
    except ValueError as exc:
        if not str(exc).startswith(field + ':'):
            raise
        return
    raise ValueError(f'undetected {field} change')


def controls(trace):
    # Mutate actual observations, not an invented second trace format.
    def omission(bad, field):
        reject(bad, bad, field)
        reject(trace, bad, field)
        reject(bad, trace, field)

    reject(trace, trace | {'seed': trace['changed_seed'][0]}, 'seed')
    reject(trace, trace | {'inputs': trace['changed_input'][0]}, 'inputs')
    for key, tick in (('changed_seed', 2), ('changed_input', 1)):
        bad = trace | {key: [trace[key][0], None]}
        omission(bad, f'{key} tick {tick} result')
    bad = deepcopy(trace)
    del bad['straight'][0]['draw']['meshes'][0]['offset']
    omission(bad, 'straight tick 0 meshes fields')
    for field, remove in (
        ('hud[0]', lambda d: d['hud'][0].pop()),
        ('hud[1] image', lambda d: d['hud'][1][0].clear()),
        ('hud[0] image source', lambda d: d['hud'][0][0][2].clear()),
        ('hud[0] destination', lambda d: d['hud'][0][1].pop()),
        ('hud[0] clip', lambda d: d['hud'][0][3].pop()),
        ('meshes surface maps', lambda d: d['meshes'][0]['surface'][4].clear()),
        ('meshes surface emissive', lambda d: d['meshes'][0]['surface'][5].clear()),
        ('rects[0]', lambda d: d['rects'][0].clear()),
    ):
        bad = deepcopy(trace)
        remove(bad['straight'][0]['draw'])
        omission(bad, 'straight tick 0 ' + field)
        bad = deepcopy(trace)
        remove(bad['prediction'])
        omission(bad, 'prediction tick 1 ' + field)
    bad = deepcopy(trace)
    bad['prediction']['meshes'][0]['rgb'] ^= 1
    reject(trace, bad, 'prediction tick 1 meshes')
    reject(bad, trace, 'prediction tick 1 meshes')
    bad['prediction']['meshes'] = None
    omission(bad, 'prediction tick 1 meshes')
    for field in ('meshes', 'canvas', 'hud', 'tags', 'bytes', 'rects'):
        bad = deepcopy(trace)
        del bad['frequent'][1]['draw'][field]
        omission(bad, f'frequent tick 1 {field}')
        bad = deepcopy(trace)
        draw = bad['corrected'][1]['draw']
        if field == 'meshes':
            draw[field][0]['rgb'] ^= 1
        elif field == 'hud':
            draw[field][0][2] ^= 1
        elif field == 'rects':
            draw[field][0][4] += 1
        elif field == 'tags':
            draw[field][0] = True
        else:
            draw[field][0] += 1
        reject(trace, bad, f'corrected tick 1 {field}')
        reject(bad, trace, f'corrected tick 1 {field}')
    for key in (*RUNS, *CASES):
        broken = trace.copy()
        del broken[key]
        reject(broken, broken, 'cases')
    broken = deepcopy(trace)
    del broken['straight'][1]
    omission(broken, 'straight tick 1 tick')
    for key in ('tick', 'result', 'draw'):
        bad = deepcopy(trace)
        del bad['straight'][2][key]
        omission(bad, 'straight tick 2 ' + key)
    bad = deepcopy(trace)
    bad['frequent'].pop()
    omission(bad, 'frequent tick 3 row')
    bad['corrected'][0]['draw']['meshes'][0]['rgb'] ^= 1
    omission(bad, 'corrected tick 0 meshes')


if __name__ == '__main__':
    paths = sys.argv[1:]
    if len(paths) not in (1, 2):
        sys.exit('usage: rom_trace.py HOST.trace [OTHER.trace]')
    traces = []
    for path in paths:
        data = json.loads(Path(path).read_bytes())
        if not isinstance(data, dict):
            sys.exit(f'{path}: missing production ROM trace object')
        print(path, {k: data.get(k) for k in (*IDENTITY, 'build')}, flush=True)
        traces.append(data)
    compare(traces[0], traces[-1])
    controls(traces[0])
    print('Matched production ROM traces; channel and missing-case controls rejected.')
