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


def validate(trace):
    same('cases', sorted(trace), sorted((*IDENTITY, *CASES, *RUNS, 'build')))
    for digest in (trace['rom'], trace['session'], trace['inputs'], trace['changed_input'][0],
                   trace['allocated'][0], trace['fault'][3],
                   *(trace['build'][k] for k in ('console', 'devkit', 'test'))):
        if not re.fullmatch('[0-9a-f]{64}', digest):
            raise ValueError('missing receipt digest')
    for key in CASES:
        if not trace[key]:
            raise ValueError(f'missing {key}')
    same('fault tick 1 class/phase', trace['fault'][:3], [1, 'guest_error', 'update'])
    same('allocated views', trace['allocated'][1], trace['cold'])
    same('prediction channels', sorted(trace['prediction']), sorted(CHANNELS))
    # Same-frame save/load and duplicate final confirmation consume no tick.
    same('work', trace['work'], dict(restores=9, resimulated=8, max_depth=1, stalls=2))
    for name in RUNS:
        rows = trace[name]
        same(name + ' ticks', [r['tick'] for r in rows], list(range(4)))
        for tick, row in enumerate(rows):
            at = f'{name} tick {tick}'
            same(at + ' fields', sorted(row), ['draw', 'result', 'tick'])
            same(at + ' channels', sorted(row['draw']), sorted(CHANNELS))
            for field in CHANNELS:
                if not row['draw'][field]:
                    raise ValueError(f'{at} missing {field}')


def compare(a, b):
    for trace in (a, b):
        validate(trace)
    for key in IDENTITY:
        same(key, a[key], b[key])
    for key, field in (('changed_seed', 'seed'), ('changed_input', 'inputs')):
        if a[key][0] == a[field] or a[key][1] == a['no_draw']:
            raise ValueError(f'{key} did not change identity and outcome')
    for tick in range(4):
        expected = a['straight'][tick]
        same(f'straight tick {tick} result', expected['result'], a['no_draw'] if tick >= 2 else None)
        for trace in (a, b):
            for name in RUNS:
                row = trace[name][tick]
                at = f'{name} tick {tick}'
                same(at + ' result', expected['result'], row['result'])
                for field in CHANNELS:
                    same(at + ' ' + field, expected['draw'][field], row['draw'][field])
    for key in CASES:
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
