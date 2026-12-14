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


def draw_channels(at, draw, slot):
    if not isinstance(draw, dict):
        raise ValueError(f'{at} channels: missing draw')
    same(at + ' channels', sorted(draw), sorted(CHANNELS))
    same(at + ' slot', draw['slot'], slot)  # spectator prediction has no seat
    for field, count in (('rects', 13), ('meshes', 1), ('canvas', 2), ('hud', 4),
                         ('bytes', 4), ('tags', 11)):
        if not isinstance(draw[field], list) or len(draw[field]) != count or None in draw[field]:
            raise ValueError(f'{at} {field}: expected {count} entries')
    mesh = draw['meshes'][0]
    same(at + ' meshes fields', sorted(mesh), ['clip', 'offset', 'rgb', 'seconds', 'standard', 'surface'])
    for field, count in (('offset', 3), ('standard', 3), ('surface', 5)):
        if not isinstance(mesh[field], list) or len(mesh[field]) != count or None in mesh[field]:
            raise ValueError(f'{at} meshes {field}: incomplete')
    if mesh['rgb'] is None or mesh['clip'] is None:
        raise ValueError(f'{at} meshes: missing color or clip')


def validate(trace):
    same('cases', sorted(trace), sorted((*IDENTITY, *CASES, *RUNS, 'build')))
    same('seed', trace['seed'], 7)
    same('no_draw tick 2 result', trace['no_draw'], score(2, 320, 149480))
    same('changed_seed tick 2 result', trace['changed_seed'], [2, score(2, 320, 152980)])
    same('changed_input tick 1 result', trace['changed_input'][1:], [score(1, 33, 121159)])
    for digest in (trace['rom'], trace['session'], trace['inputs'], trace['changed_input'][0],
                   trace['allocated'][0], trace['fault'][3],
                   *(trace['build'][k] for k in ('console', 'devkit', 'test'))):
        if not re.fullmatch('[0-9a-f]{64}', digest):
            raise ValueError('missing receipt digest')

    same('fault tick 1 class/phase', trace['fault'][:3], [1, 'guest_error', 'update'])
    same('allocated views', trace['allocated'][1], trace['cold'])
    if trace['allocated'][0] == trace['rom']:
        raise ValueError('allocated: unchanged ROM')

    # Same-frame save/load and duplicate final confirmation consume no tick.
    same('work', trace['work'], dict(restores=9, resimulated=8, max_depth=1, stalls=2))
    for name in RUNS:
        rows = trace[name]
        same(name + ' ticks', [r['tick'] for r in rows], list(range(4)))


def compare(a, b):
    for trace in (a, b):
        validate(trace)
    for key in IDENTITY:
        same(key, a[key], b[key])
    # Distinct scores and seeds are pinned above. Verify the input identity too.
    if a['changed_input'][0] == a['inputs']:
        raise ValueError('changed_input: unchanged inputs')
    for tick in range(4):
        if tick == 1:
            for trace in (a, b):
                draw_channels('prediction tick 1', trace['prediction'], None)
            for field in CHANNELS:
                same('prediction tick 1 ' + field, a['prediction'][field], b['prediction'][field])
        expected = a['straight'][tick]
        same(f'straight tick {tick} result', expected['result'], a['no_draw'] if tick >= 2 else None)
        for trace in (a, b):
            for name in RUNS:
                row = trace[name][tick]
                at = f'{name} tick {tick}'
                same(at + ' fields', sorted(row), ['draw', 'result', 'tick'])
                draw_channels(at, row['draw'], 1)
                same(at + ' result', expected['result'], row['result'])
                for field in CHANNELS:
                    same(at + ' ' + field, expected['draw'][field], row['draw'][field])
    rects = a['straight'][3]['draw']['rects']
    same('cold tick 3 rects', a['cold'], [{'slot': s, 'rects': rects} for s in (1, 2)])
    for key in CASES:
        if key != 'prediction':
            same(key, a[key], b[key])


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
    reject(trace, trace | {'seed': trace['changed_seed'][0]}, 'seed')
    reject(trace, trace | {'inputs': trace['changed_input'][0]}, 'inputs')
    for key, tick in (('changed_seed', 2), ('changed_input', 1)):
        bad = trace | {key: [trace[key][0], None]}
        reject(bad, bad, f'{key} tick {tick} result')
    bad = deepcopy(trace)
    del bad['straight'][0]['draw']['meshes'][0]['offset']
    reject(bad, bad, 'straight tick 0 meshes fields')
    bad = deepcopy(trace)
    bad['prediction']['meshes'][0]['rgb'] ^= 1
    reject(trace, bad, 'prediction tick 1 meshes')
    bad['prediction']['meshes'] = None
    reject(bad, bad, 'prediction tick 1 meshes')
    for field in ('meshes', 'canvas', 'hud', 'tags', 'bytes', 'rects'):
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
    for key in (*RUNS, *CASES):
        broken = trace.copy()
        del broken[key]
        reject(broken, broken, 'cases')
    broken = deepcopy(trace)
    del broken['straight'][1]
    reject(broken, broken, 'straight ticks')


if __name__ == '__main__':
    paths = sys.argv[1:]
    if len(paths) not in (1, 2):
        sys.exit('usage: rom_trace.py HOST.trace [OTHER.trace]')
    traces = []
    for path in paths:
        data = json.loads(Path(path).read_bytes())
        print(path, {k: data.get(k) for k in (*IDENTITY, 'build')}, flush=True)
        traces.append(data)
    compare(traces[0], traces[-1])
    controls(traces[0])
    print('Matched production ROM traces; channel and missing-case controls rejected.')
