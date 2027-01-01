"""Qualify a clean native Console + DevKit installation, then test process edges."""
import argparse
import json
import os
from pathlib import Path
import platform
from random import Random
import shutil
import struct
import subprocess as sp
import sys
import tempfile
import wave

import kit_support
from pickup_support import SESSION, digest, passed, pickup_trace, recording, write_pickup_inputs
from render_support import png


WINDOWS = os.name == 'nt'
SUFFIX = '.exe' if WINDOWS else ''
APPS = ('ax-console' + SUFFIX, 'ax-devkit' + SUFFIX)


def metadata():
    return json.loads(sp.check_output(['cargo', 'metadata', '--locked', '--offline',
                                      '--no-deps', '--format-version', '1']))


def check_bins(data):
    root = Path(data['workspace_root'])
    actual = sorted((p['name'], t['name'], Path(t['src_path']).relative_to(root).as_posix())
                    for p in data['packages'] for t in p['targets'] if 'bin' in t['kind'])
    if actual != [
        ('ax-core', 'ax-console', 'apps/console/main.rs'),
        ('ax-core', 'ax-devkit', 'apps/devkit/main.rs'),
        ('ax-core', 'copy-floor', 'tools/copy_floor.rs'),
        ('material-inspector', 'material-inspector', 'fixtures/material-inspector/src/main.rs'),
    ]:
        raise ValueError(f'unreviewed workspace bins: {actual}')


def check_files(install, expected):
    names = sorted(p.name for p in install.iterdir())
    if names != list(APPS):
        raise ValueError(f'unexpected stage contents: {names}')
    for name in names:
        path = install / name
        if path.is_symlink() or not path.is_file() or digest(path.read_bytes()) != expected[name]:
            raise ValueError(f'wrong stage identity: {name}')


def applications(source):
    return {name: kit_support.read(source / name) for name in APPS}


def stage_pair(source, root, revision):
    apps = applications(source)
    expected = {name: digest(data) for name, data in apps.items()}
    kit_support.stage(root, revision, apps)
    check_files(root / 'kit/apps', expected)
    return expected


def check_attachment(exe):
    # This parent has a private console. Observe membership, never send signals.
    import ctypes as c
    import msvcrt
    import time

    kernel = c.WinDLL('kernel32')

    def members():
        ids = (c.c_ulong * 32)()
        n = kernel.GetConsoleProcessList(ids, len(ids))
        assert 0 < n <= len(ids) and os.getpid() in ids[:n]
        return ids[:n]

    attached = []
    for missing in ('stdin', 'stdout', 'none', 'stderr'):
        info = sp.STARTUPINFO()
        info.dwFlags |= sp.STARTF_USESTDHANDLES
        handles = []
        with open(os.devnull, 'rb') as inp, tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
            for name, attr, stream in [('stdin', 'hStdInput', inp), ('stdout', 'hStdOutput', out),
                                       ('stderr', 'hStdError', err)]:
                handle = 0
                if missing != name:
                    handle = msvcrt.get_osfhandle(stream.fileno())
                    os.set_handle_inheritable(handle, True)
                    handles.append(handle)
                setattr(info, attr, handle)
            info.lpAttributeList = {'handle_list': handles}
            args = 'run game.axrom --session session.json --ticks 120 --neutral --paced --out'
            p = sp.Popen([exe, *args.split(), missing], cwd=exe.parent, startupinfo=info)
            try:
                deadline = time.monotonic() + 15
                seen = sampled = False
                while p.poll() is None and time.monotonic() < deadline:
                    if (exe.parent / missing).is_dir():
                        seen |= p.pid in members()
                        sampled = True
                    time.sleep(.02)
                assert p.wait(timeout=1) == 0 and sampled
            finally:
                if p.poll() is None:
                    p.kill()
                    p.wait(timeout=5)
            report = json.loads((exe.parent / missing / 'report.json').read_bytes())
            assert report['last_confirmed'] == 119
            if seen:
                attached.append(missing)
            print('missing', missing, 'attached', seen, 'confirmed', report['last_confirmed'])
            assert sp.run([exe, 'unknown'], startupinfo=info, timeout=10).returncode == 2
            err.seek(0)
            assert (b'invalid_input: usage' in err.read()) == (missing != 'stderr')
            assert out.seek(0, 2) == 0
    screen = os.open('CONOUT$', os.O_RDONLY)
    try:
        text = c.create_unicode_buffer(4096)
        count = c.c_ulong()
        assert kernel.ReadConsoleOutputCharacterW(c.c_void_p(msvcrt.get_osfhandle(screen)),
                                                 text, len(text), 0, c.byref(count))
        assert text[:count.value].count('invalid_input: usage') == 1
    finally:
        os.close(screen)
    assert attached == ['stderr'], attached


def cli(exe, root, env, args, code=0):
    argv = args.split() if isinstance(args, str) else args
    p = sp.run([exe, *argv], cwd=root, env=env, timeout=45,
               stdin=sp.DEVNULL, capture_output=True, start_new_session=not WINDOWS,
               creationflags=sp.CREATE_NO_WINDOW if WINDOWS else 0)
    assert p.returncode == code and bool(p.stderr) == bool(code), p
    assert not code or b'Receipt:' not in p.stdout, p
    print(exe.name, args, code, p.stderr.decode().strip())
    return p


def check_help(exe, root, env, syntax, error):
    before = set(root.iterdir())
    version = cli(exe, root, env, '--version').stdout.decode().split()
    assert version[0] == exe.stem and version[-2:] == ['SHA-256', digest(exe.read_bytes())]
    assert set(root.iterdir()) == before
    for args in ('-h', '--help'):
        p = cli(exe, root, env, args)
        assert p.stdout.startswith(f'usage: {exe.stem} '.encode()), p
        assert all(part in p.stdout for part in syntax), p
        for part in (b'--version', b'bare file names', b'cd stage', b'1-4096', b'1-65535', b'120 Hz',
                     b'3600 ticks', b'30 seconds', b'Windows', b'--split-kbm',
                     b'declared actions', b'WASD', b'gamepads', b'right, left', b'ax-console game.axrom', b'F8',
                     b'software-vulkan', b'CPU Vulkan adapter', b'vulkaninfo'):
            assert part in p.stdout, (part, p)
        assert (b'--capture' in p.stdout) == (b'--capture' in syntax), p
        for private in (b'--ax-compile-worker', b'--devkit-out', b'--workshop'):
            assert private not in p.stdout, p
        assert set(root.iterdir()) == before
    topics = (('test', (b'--scenario', b'--capture', b'--paced')),
              ('explore', (b'--scenario', b'--seed', b'--runs', b'--reduce'))) if exe.stem == 'ax-devkit' else (
        ('run', (b'--check-draw', b'--frames', b'--replay', b'--out')),
        ('check-texture', (b'--fit', b'--local-slots', b'--size')))
    for command, options in topics:
        help_text = cli(exe, root, env, command + ' --help').stdout
        assert help_text.startswith(f'usage: {exe.stem} {command} '.encode())
        assert all(option in help_text for option in options)
        assert cli(exe, root, env, command + ' -h').stdout == help_text
        assert set(root.iterdir()) == before
        cli(exe, root, env, command, error)
    for args in ('unknown', 'unknown --help', '--help extra', '-h --help', '--version extra'):
        p = cli(exe, root, env, args, error)
        assert not p.stdout and b'--help' in p.stderr, p
        assert set(root.iterdir()) == before


def check_mixed(run, root, console, env):
    run('copy pulse duel')
    project = root / 'duel'
    spec = project / 'tests.json'
    saved = spec.read_bytes()
    checked = json.loads(run('validate duel --json').stdout)
    assert not checked['errors'] and '--luau-lsp' in checked['skipped'][0]
    # Independent diagnostics survive a failed link. No analyzer or Game needed.
    broken = {'main.luau': b'--@import missing absent\n', 'session.json': b'[]',
              'tests.json': b'{}', 'drive.wav': b'broken'}
    originals = {name: (project / name).read_bytes() for name in broken}
    for name, bad in broken.items():
        (project / name).write_bytes(bad)
    checked = json.loads(run('validate duel --json', 1).stdout)
    assert sorted(error['location'] for error in checked['errors']) == sorted(broken), checked
    assert 'absent.luau' in str(checked['errors']) and checked['skipped']
    for name, data in originals.items():
        (project / name).write_bytes(data)
    for key, value in [('version', 2), ('seed', 55), ('tick', 3)]:
        suite = json.loads(saved)
        suite['scenarios'][0]['expect'][key] = value
        spec.write_bytes(json.dumps(suite).encode())
        issue, = json.loads(run('validate duel --json', 1).stdout)['errors']
        assert issue['code'] == 'tests' and f'guard: expect.{key}' in issue['detail'], issue
    spec.write_bytes(saved)
    before = set(root.glob('ax-test-*'))
    output = run('test duel').stdout
    assert all(passed(output, name) for name in (b'guard', b'dodge', b'bank', b'crossfire'))
    stage, = set(root.glob('ax-test-*')) - before
    schema = json.loads((stage / 'schema.json').read_bytes())
    assert [(a['name'], a['kind']) for a in schema['actions']] == [
        ('drive', 'vector'), ('fire', 'button'), ('aim', 'vector'), ('guard', 'button')]
    corrected, replay, straight = [json.loads((stage / f'{kind}-1/report.json').read_bytes())
                                   for kind in ('case', 'replay', 'straight')]
    assert corrected['trace_sha256'] == replay['trace_sha256'] == straight['trace_sha256']
    assert (corrected['restores'], corrected['resimulated'], corrected['stalls']) == (1, 2, 1)
    assert not straight['restores'] and not straight['stalls']

    # Pulse's bank shot is predicted away for twelve ticks. Use one ear for
    # both rosters and require the same three starts and the same output.
    plan = (project / 'bank.toml').read_bytes()
    assert (stage / 'audio-2.toml').read_bytes() == plan
    replay_cmd = 'run game.axrom --replay case-2.axr'
    receipts = {name: json.loads((stage / name / 'report.json').read_bytes())
                for name in ('case-2', 'replay-2', 'straight-2')}
    for name, receipt in receipts.items():
        assert receipt['trace_sha256'] == receipts['case-2']['trace_sha256']
        assert receipt['audio']['starts'] == 3 and receipt['audio']['clipped'] == [0, 0]
        assert receipt['audio']['mix']['max_confirmation_lag'] == (0 if name == 'straight-2' else 12)
    for leaf in ('mix.wav', 'cues.tsv'):
        assert len({(stage / name / leaf).read_bytes() for name in receipts}) == 1
    with wave.open(str(stage / 'replay-2/mix.wav'), 'rb') as w:
        assert (w.getframerate(), w.getnchannels(), w.getsampwidth(), w.getnframes()) == (48000, 2, 2, 6000)
        assert w.readframes(400) == bytes(1600) and any(w.readframes(400))
        replay = receipts['replay-2']
        bank = dict(player_sha256=replay['identity']['player_sha256'],
                    trace_sha256=replay['trace_sha256'], starts=replay['audio']['starts'],
                    rate=w.getframerate(), frames=w.getnframes(), channels=w.getnchannels(),
                    mix_sha256=digest((stage / 'replay-2/mix.wav').read_bytes()))
    (stage / 'wrong.toml').write_bytes(plan.replace(b'201,"bank"', b'202,"bank"'))
    cli(console, stage, env, f'{replay_cmd} --audio wrong.toml --out missed', 1)
    mismatch = json.loads((stage / 'missed/report.json').read_bytes())
    assert mismatch['reason'] == 'audio_mismatch' and mismatch['first_difference']['frame'] == 400

    # The rest and the attack share a window. Right crosses first, left at 630.
    (stage / 'peak.toml').write_text('version=1\nstart=0\nend=15\nslot=1\n[[peaks]]\n'
                                     'start=0\nend=800\nleft=[0.0,0.15]\nright=[0.0,0.01]\n')
    cli(console, stage, env, f'{replay_cmd} --audio peak.toml --out excess', 1)
    diff = json.loads((stage / 'excess/report.json').read_bytes())['first_difference']
    assert (diff['audio'], diff['channel'], diff['tick'], diff['frame']) == ('peak', 'right', 1, 403)

    # Muffle only the second pilot's ricochet. Keep one confirmed bank cue.
    entry = project / 'main.luau'
    source = entry.read_bytes()
    entry.write_bytes(source.replace(b'gain=0.25}', b'gain=0.25, listener_gain={[2]=0.25}}'))
    before = set(root.glob('ax-test-*'))
    run('test duel --scenario bank')
    changed, = set(root.glob('ax-test-*')) - before
    for game in (stage, changed):
        (game / 'second.toml').write_text('version=1\nstart=0\nend=15\nslot=2\n')
        cli(console, game, env, f'{replay_cmd} --audio second.toml --out second')
        assert (game / 'second/cues.tsv').read_bytes() == (stage / 'case-2/cues.tsv').read_bytes()
    assert (stage / 'case-2/mix.wav').read_bytes() == (changed / 'case-2/mix.wav').read_bytes()
    assert (stage / 'second/mix.wav').read_bytes() != (changed / 'second/mix.wav').read_bytes()

    # A partial run keeps the last complete recording. A completed mismatch
    # replaces both. The two earlier sets have explicit Console outputs.
    before = set(root.glob('ax-test-*'))
    run('test duel --scenario bank')
    good, = set(root.glob('ax-test-*')) - before

    # y=56 occurs during the repeated update, after six forward updates.
    line = source.split(b'local length =', 1)[0].count(b'\n') + 1
    entry.write_bytes(source.replace(b'local length =',
        b'assert(i ~= 1 or s.y[i] ~= 56, "corrected drive")\n        local length ='))
    before = set(root.glob('ax-test-*'))
    output = run('test duel --scenario dodge', 1).stdout
    assert f'main.luau:{line}: update tick 4: corrected drive'.encode() in output
    failed, = set(root.glob('ax-test-*')) - before
    fault = json.loads((failed / 'case-1/report.json').read_bytes())
    assert (fault['failed_tick'], fault['forward'], fault['restores']) == (4, 6, 1)
    assert not (failed / 'case-1/run.axr').exists()
    assert (good / 'case-2/mix.wav').is_file()
    entry.write_bytes(source)

    # The two sticks have independent effects on the outcome.
    for tick, action, value, watch in [(4, 'drive', [0, 0], b'y.1'), (0, 'aim', [0, 32767], b'score.1')]:
        suite = json.loads(saved)
        axes = suite['scenarios'][1]['axes']
        next(row for row in axes if row[:3] == [tick, 1, action])[3] = value
        spec.write_text(json.dumps(suite))
        assert watch in run('test duel --scenario dodge', 1).stdout
        assert not good.exists() and not failed.exists()
        assert (stage / 'second/mix.wav').is_file() and (changed / 'second/mix.wav').is_file()

    before = set(root.glob('ax-test-*'))
    for row, rule in [([0, 1, 'drive', [0, 0]], b'duplicate'), ([2, 1, 'drive', [0, 0]], b'chronological'),
                      ([8, 1, 'drive', [0, 0]], b'chronological'), ([7, 0, 'drive', [0, 0]], b'slot'),
                      ([7, 3, 'aim', [0, 0]], b'slot'), ([7, 1, 'aim', [32767, 1]], b'unit length'),
                      ([7, 1, 'gas', 100], b'unknown action'), ([7, 1, 'fire', 1], b'held'),
                      ([7, 1, 'aim', 1], b'[x,y]'), ([7, 1, 'aim', [-32769, 0]], b'-32768')]:
        suite = json.loads(saved)
        axes = suite['scenarios'][1]['axes']
        axes.insert(0 if row[0] == 0 else len(axes), row)
        spec.write_text(json.dumps(suite))
        assert rule in run('test duel', 1).stderr
    suite = json.loads(saved)
    spec.write_text(json.dumps(dict(suite, buttons=['guard', 'fire'])))
    assert b'button names' in run('test duel', 1).stderr
    assert set(root.glob('ax-test-*')) == before

    # Independently check the second scalar and delta lanes, including expiry.
    manifest = project / 'ax.toml'
    manifest.write_text(manifest.read_text().replace('["guard", "button"]',
        '["guard", "button"], ["lt","scalar"], ["pan","delta"], ["rt","scalar"], ["look","delta"]'))
    suite['scenarios'][0]['axes'] = [[0, 2, 'rt', 65535], [0, 2, 'look', [-32768, 32767]]]
    spec.write_text(json.dumps(suite))
    run('test duel --scenario guard')
    stage, = set(root.glob('ax-test-*')) - before
    samples = list(struct.iter_unpack('<QQQhhhhHHhhhh', (stage / 'inputs-0.bin').read_bytes()))
    assert samples[1] == (1, 1, 0, 0, 0, 0, 0, 0, 65535, 0, 0, -32768, 32767)
    assert samples[3] == (1, 0, 0, 0, 0, 0, 0, 0, 65535, 0, 0, 0, 0)
    assert samples[2] == (1, 1, 2) + (0,) * 10
    return bank


def check_offline(run, root, console, env):
    # Keep the observations before the distribution's temporary stage goes away.
    result: dict[str, object] = {'case': 'Pulse bank'}
    try:
        result['bank'] = check_mixed(run, root, console, env)
        result['case'] = 'Cue encore'
        run('copy cue band')
        before = set(root.glob('ax-test-*'))
        assert passed(run('test band --scenario encore').stdout, b'encore')
        stage, = set(root.glob('ax-test-*')) - before
        for name in ('case-0', 'replay-0', 'straight-0'):
            music = json.loads((stage / name / 'report.json').read_bytes())['audio']['music']
            assert (music['starts'], music['wraps'], music['peak_players'], music['errors']) == (2, 1, 1, 0)
            if name == 'replay-0':
                result['encore'] = {k: music[k] for k in ('starts', 'wraps', 'peak_players', 'errors')}
        del result['case']
        return stage
    finally:
        if path := os.environ.get('AX_OFFLINE_REPORT'):
            with Path(path).open('x') as f:
                json.dump(result, f)
            if 'case' in result and (output := os.environ.get('GITHUB_STEP_SUMMARY')):
                with Path(output).open('a') as f:
                    print('Offline sound failed during', result['case'], file=f)


def public_guest_error(report, message):
    # Only the paired developer receipt gets guest text and a source line.
    assert report.pop('game_line') > 0 and message.endswith(report['detail'])
    report['detail'] = None


def check_faults(run, root, console, env):
    run('copy pickup faults')
    project = root / 'faults'
    entry = project / 'main.luau'
    update = ('local function update()\n    BODY\nend\n'
              'return {init=function()end,update=update,draw=function()end}')
    draw = ('local function noop() end\nlocal function draw()\n'
            '    local world = {1,0,0, 0,1,0, 0,0,1, 0,0,0}\n'
            '    ax.mesh("pickup", world)\n    BODY\nend\n'
            'return {init=noop,update=noop,draw=draw,sample={tick=0}}')
    entry.write_text(update.replace('BODY', 'assert(math.sqrt(25)==5)'))
    run('check faults healthy')
    (project / 'drive.luau').write_bytes(
        b'--@module game 1\r\n--@import steer wheel\r\nreturn function() steer() end')
    (project / 'wheel.luau').write_bytes(
        b'--@module game 1\r\nreturn function()\r\n  ax.input(0)\r\nend\r\n')
    for case, source, message in [
        ('assertion', update.replace('BODY', 'assert(false, "drive vector must be finite")'),
         'main.luau:2: update tick 0: drive vector must be finite'),
        ('missing', update.replace('BODY', 'local car = {}; local t = car.engine.rpm'),
         "main.luau:2: update tick 0: attempt to index nil with 'rpm'"),
        ('module', '--@import turn drive\n' + update.replace('BODY', 'turn()'),
         'wheel.luau:3: update tick 0: input requires update and a valid slot'),
        ('root', '--@import turn drive\n' + update.replace('BODY', 'error({})'),
         'main.luau:3: update tick 0: non-string Game error'),
        ('loading', 'error("bad data", 0)\nreturn {}', 'main.luau:1: load: bad data'),
        ('boot', 'return {init=function()\n error("bad seed")\nend,update=function()end,draw=function()end}',
         'main.luau:2: init: bad seed'),
        ('mesh-id', draw.replace('BODY', 'ax.mesh("frag_" .. tostring(ax.view().sample.tick), world)'),
         'main.luau:5: draw tick 0, view 1: Unknown mesh ID. Declare it under [meshes] in ax.toml. '
         'Game cannot create or fracture geometry at runtime.'),
        ('mesh-world', draw.replace('BODY', 'ax.mesh("pickup", {1,0,0, 0,1,0, 0,0,1, 0,0})'),
         'main.luau:5: draw tick 0, view 1: expected a 12-number affine world transform'),
        ('caught-map', draw.replace('BODY', 'assert(not pcall(ax.mesh, "pickup", world, {base_map=9999}))\n'
                                           '    error("later draw failure", 0)'),
         'main.luau:6: draw tick 0, view 1: later draw failure'),
        ('replacement', update.replace('BODY', 'string.gsub(string.rep("x",500), "x", function()\n'
                                               '        error("bad replacement", 0)\n    end)'),
         'main.luau:3: update tick 0: bad replacement'),
        ('limitwork', update.replace('BODY', 'while true do end'), 'work_budget'),
        ('limitheap', update.replace('BODY', 'local s="x"; for i=1,24 do s=s..s end'), 'memory_budget'),
    ]:
        entry.write_text(source)
        stage = root / f'fault-{case}'
        err = run(f'check faults {stage.name}', 1).stderr
        assert message.encode() in err and len(err) <= 4096, err
        report = json.loads((stage / 'receipt/report.json').read_bytes())
        assert report['exit'] == 4 and report['partial']
        if report['reason'] == 'guest_error':
            public_guest_error(report, message)
        else:
            assert report['reason'] == message and report['detail'] is None
        draw_check = ' --check-draw' if report['phase'] == 'draw' else ''
        direct = cli(console, stage, env,
                     f'run game.axrom --session session.json --ticks 14 --neutral{draw_check} --out direct', 4)
        assert b'.luau' not in direct.stderr and b'drive vector' not in direct.stderr
        assert json.loads((stage / 'direct/report.json').read_bytes()) == report

    # Public Console can identify a draw overrun without revealing the text.
    (root / 'label-session.json').write_bytes((project / 'session.json').read_bytes())
    view_limit = 40_000
    labels = [('text', 'A', n, 0) for n in (6250, 2500, 1000, 100)]
    labels += [(call, ch, view_limit // 4, 4) for call, ch in
               [('text', 'A'), ('text_size', 'A'), ('text', r'\n')]]
    for i, (call, ch, count, code) in enumerate(labels):
        args = '' if call == 'text_size' else ',0,0,0xffffffff'
        entry.write_text('local function noop() end\nreturn {init=noop,update=noop,'
                         f'draw=function() ax.{call}(2,if ax.view().slot==1 then "P1" else "{ch * count}"{args}) end}}')
        run(f'export faults label-{i}.axrom')
        args = f'draw label-{i}.axrom --session label-session.json --ticks 2 --neutral --out label-{i}'
        result = cli(console, root, env, args, code)
        report = json.loads((root / f'label-{i}/report.json').read_bytes())
        assert report['exit'] == code and report['partial'] == bool(code)
        assert report['limits']['work_per_view'] == view_limit
        first, last = report['limits']['draw_breakdown']
        assert first['complete'] and first['text'] == 8
        assert last['complete'] == (code == 0)
        for view in (first, last):
            assert sum(n for k, n in view.items() if k != 'complete') == view_limit
            assert view['text'] % 4 == 0 and view['luau'] > 0
        if not code:
            assert last['text'] == 4 * count
            assert report['limits']['draw_work'] == [view_limit - v['remaining'] for v in (first, last)]
        else:
            assert report['reason'] == 'work_budget' and report.get('game_line') is None
            unit = 'HUD quad' if call == 'text' and ch == 'A' else 'character'
            assert last['remaining'] < 4 and f"ax.{call}: {unit} {last['text'] // 4 + 1} " in report['detail']
            assert b'AAAA' not in result.stderr and b'.luau' not in result.stderr
            assert str(view_limit) in report['detail'] and 'needs 4 work units' in report['detail']

    # An invalid basis must never produce a completed view, even with work left.
    entry.write_text('local function noop() end\nreturn {init=noop,update=noop,'
                     'draw=function() ax.mesh("pickup",{0,0,0, 0,1,0, 0,0,1, 0,0,0}) end}')
    run('export faults singular.axrom')
    cli(console, root, env, 'draw singular.axrom --session label-session.json --ticks 2 --neutral --out singular', 4)
    report = json.loads((root / 'singular/report.json').read_bytes())
    view, = report['limits']['draw_breakdown']
    assert report['reason'] == 'guest_error' and not view['complete'] and view['mesh'] == 27


def check_load_material(run, root, smoke):
    # A separate Workshop worker must be able to check the same linked
    # recipe that Console will run. Two names share one job on the cranes.
    run('copy winch paint')
    project = root / 'paint'
    (project / 'ink.luau').write_bytes(
        b'--@module texture 1\nreturn function(j) buffer.fill(j.layers.base,0,255) end\n')
    manifest = project / 'ax.toml'
    left, right, rest = manifest.read_bytes().split(b'mesh = "crane"')
    finish = b"""
generator = "ink"
version = 1
width = 1
height = 1
layers = { base = "rgba8" }
"""
    manifest.write_bytes(left + b'mesh = "crane"\nmaterials = { 2 = "white" }'
                         + right + b'mesh = "crane"\nmaterials = { 2 = "snow" }'
                         + rest + b'\n[generators.ink]\nversion = 1\n'
                         + b'[materials.white]' + finish + b'[materials.snow]' + finish)
    main = project / 'main.luau'
    draw = main.read_bytes()
    assert draw.count(b'materials = {Ivory') == 1
    main.write_bytes(draw.replace(b'materials = {Ivory', b'material = stand.material, materials = {Ivory'))
    qualified = run('qualify paint').stdout
    ledger = json.loads(run('export paint painted.axrom --workshop').stdout)
    game = (root / 'painted.axrom').read_bytes()
    assert bytes(ledger['digest']).hex() == digest(game)
    block = json.loads(run('inspect rom painted.axrom').stdout)['material_block']
    assert block['outputs']['white']['recipe'] == block['outputs']['snow']['recipe']
    assert len(block['generation']['jobs']) == 1 and block['generation']['planned_rgba8_bytes'] == 4
    run('check paint painted')
    assert (root / 'painted/game.axrom').read_bytes() == game
    usage = smoke('painted')['limits']['generation']
    assert usage['jobs'] == 1 and usage['work'] > 0
    assert str(usage['work']).encode() in qualified.split()


def check_properties(run, root, console, env):
    run('copy pickup goals')
    spec = root / 'goals/tests.json'
    saved = json.loads(spec.read_bytes())
    case = saved['scenarios'][2]
    saved['scenarios'] = [case]
    # Only an explicit string with properties may relax the exact result.
    case['expect'] = {'observed': None}
    spec.write_text(json.dumps(saved))
    assert b'unknown field `observed`' in run('test goals', 1).stderr
    case['expect'] = 'observed'
    spec.write_text(json.dumps(saved))
    assert b'needs replay.properties' in run('test goals', 1).stderr
    plan = case['replay']
    del plan['checks']
    plan['properties'] = [
        dict(watch='x.2', rule='always', value=[80, 140], through=182),
        dict(watch='score.1', rule='never', value=1, through=182),
        {'watch': 'score.2', 'rule': 'eventually', 'value': 1, 'from': 178, 'through': 181},
        dict(watch='score.2', rule={'enter': 1}, value=1, through=182),
    ]

    def test(code):
        spec.write_text(json.dumps(saved))
        prior = set(root.glob('ax-test-*'))
        output = run('test goals', code).stdout
        folder, = set(root.glob('ax-test-*')) - prior
        assert b'Reproduce: ax-console run game.axrom --replay case-0.axr' in output, output
        return output, folder

    original = case['changes']
    for delay in (0, 2):
        if delay:
            case['ticks'] += delay
            case['held'] = [0, 0]
            case['changes'] = [[delay, [1, 1]]] + [[t + delay, row] for t, row in original]
            plan['from'] += delay
        output, folder = test(0)
        assert b'rollback verified' in output
        reports = [json.loads((folder / f'{tag}-0/report.json').read_bytes())
                   for tag in ('case', 'replay', 'straight')]
        assert [r['resimulated'] for r in reports] == [2, 2, 0]
        assert {r['result']['tick'] for r in reports} == {179 + delay}
        assert len({r['trace_sha256'] for r in reports}) == 1

    for deadline, double, tick, value, index in [(180, False, 180, 0, 2), (181, True, 364, 2, 3)]:
        plan['properties'][2]['through'] = deadline
        if double:
            # Release after the reset and give the same player a second round.
            case['ticks'] = 365
            case['changes'].append([185, [0, 1]])
            plan['properties'][3]['through'] = 364
        output, folder = test(1)
        assert f'late failed: tick {tick}:'.encode() in output, output
        diff = json.loads((folder / 'case-0/report.json').read_bytes())['first_difference']
        assert (diff['watch'], diff['property'], diff['tick'], diff['actual']) == ('score.2', index, tick, value)
        assert diff['expected']['rule'] == plan['properties'][index]['rule']
        detached = root / f'goal-{tick}'
        detached.mkdir()
        for name in ('game.axrom', 'case-0.axr'):
            shutil.copyfile(folder / name, detached / name)
        command = output.split(b'Reproduce: ax-console ', 1)[1].splitlines()[0].decode()
        cli(console, detached, env, command, 1)
        assert json.loads((detached / 'reproduce-0/report.json').read_bytes())['first_difference'] == diff


def check_explore(run, root, console, env):
    run('copy pickup race-search')
    game = root / 'race-search'
    case = dict(name='movement', ticks=8, held=[0, 0], expect='observed',
                replay=dict(watches=[['x', 1]], properties=[
                    dict(watch='x.1', rule='always', value=[0, 160], through=7)]))
    spec = game / 'search.json'
    spec.write_text(json.dumps(dict(version=1, buttons=['move'], scenarios=[case])))
    entry = game / 'main.luau'
    original = entry.read_text()
    hook = 'local function update()'
    bug = 'if ax.held(1, move) and ax.held(2, move) then error("both raced") end'
    entry.write_text(original.replace(hook, hook + '\n    ' + bug))
    flags = '--suite search.json --scenario movement --seed 7 --runs 2 --reduce 12'
    found = run(f'explore race-search found {flags}', 1)
    assert b'Reduction complete' in found.stderr, found
    base = root / 'found'
    assert {p.name for p in base.iterdir()} == {'original', 'reduced'}
    for name in ('original', 'reduced'):
        folder = base / name / 'run'
        evidence = json.loads((folder / 'failure.json').read_bytes())
        failure = evidence['failure']
        assert (evidence['seed'], evidence['run']) == (7, 1)
        assert (failure['reason'], failure['tick'], failure['detail']) == ('guest_error', 0, 'both raced')
        assert failure['rom'] == digest((folder / 'game.axrom').read_bytes())
        cmd, = (folder / 'rerun.txt').read_text().splitlines()
        cli(console, folder, env, cmd.removeprefix('ax-console '), 4)
        report = json.loads((folder / 'case-0/report.json').read_bytes())
        public_guest_error(report, 'both raced')
        assert json.loads((folder / 'rerun-case-0/report.json').read_bytes()) == report
        assert report['identity']['inputs_sha256'] == digest((folder / 'inputs-0.bin').read_bytes())
        saved = folder / 'scenario.json'
        trace, = json.loads(saved.read_bytes())['scenarios']
        assert trace['held'] == [1, 1] and bool(trace['changes']) == (name == 'original')
        shutil.copyfile(saved, game / f'{name}.json')
    entry.write_text(original)
    for name in ('original', 'reduced'):
        result = run(f'test race-search --suite {name}.json')
        assert b'rollback verified' in result.stdout, result
    passed = run(f'explore race-search fixed {flags}')
    assert b'Verified rollback in 2.' in passed.stdout, passed
    assert not list((root / 'fixed').iterdir())

    # View 1 on the first display and view 1 on the second fail at the same
    # tick and source line. Clearing all controls must not switch the failure.
    manifest = game / 'ax.toml'
    manifest.write_bytes(manifest.read_bytes().replace(b'[[2], [2, 1, 1]]', b'[[16]]'))
    roster = game / 'session.json'
    session = json.loads(roster.read_bytes())
    session.update(player_count=16, slots=list(range(1, 17)), teams=[None]*16, starting_saves=[None]*16)
    roster.write_text(json.dumps(session))
    entry.write_text('local target = 1\nreturn {init=function() end,\n'
                     'update=function() target = if ax.held(1,1) then 1 else 5 end,\n'
                     'draw=function() if ax.view("grid").slot == target then error("wrong view") end end}')
    case = dict(name='seats', ticks=4, held=[0]*16,
                expect=dict(version=1, seed=session['seed'], tick=3, scores=[0]*16))
    spec.write_text(json.dumps(dict(version=1, buttons=['move'], scenarios=[case])))
    control = run('test race-search --suite search.json', 1)
    assert b'slots 5-8, view 1: wrong view' in control.stdout, control
    result = run('explore race-search groups --suite search.json --scenario seats --seed 1 --runs 1 --reduce 1', 1)
    assert b'view 1: wrong view' in result.stdout and b'budget exhausted' in result.stderr, result
    evidence = json.loads((root / 'groups/original/run/failure.json').read_bytes())
    assert evidence['failure']['draw_slots'] == [1, 2, 3, 4] and not (root / 'groups/reduced').exists()


def check_distribution(install, root, env, hashes, debug_console):
    console, kit = (install / name for name in APPS)

    def run(args, code=0):
        return cli(kit, root, env, args, code)

    def smoke(name):
        folder = root / name
        report = json.loads((folder / 'receipt/report.json').read_bytes())
        rom = digest((folder / 'game.axrom').read_bytes())
        assert report['exit'] == 0 and not report['partial'] and report['forward'] == 14
        assert report['identity']['player_sha256'] == hashes[console.name]
        assert report['identity']['rom_sha256'] == rom and 'graphics' not in report
        assert report['identity']['effective'] == ['cpu_game']
        assert report['limits']['draw_tick'] == 0
        assert report['limits']['draw_breakdown'] and all(v['complete'] for v in report['limits']['draw_breakdown'])
        print(name, 'Console', report['exit'], rom, report['result'])
        return report

    check_help(console, root, env, (b'run ', b'--session', b'--ticks', b'--out', b'--replay', b'--frames', b'--audio'), 2)
    check_help(kit, root, env, (b'examples', b'export PROJECT_DIR', b'test PROJECT_DIR', b'--capture',
                                b'copy pulse duel', b'--scenario dodge', b'--@import hit beam', b'ax-game.d.luau'), 1)
    check_files(install, hashes)
    stage = check_offline(run, root, console, env)
    # A dotted plan is a local file. Only the complete numeric range wins over a file.
    replay = 'run game.axrom --replay case-0.axr'
    (stage / '0..2.toml').write_bytes(b'version=1\nstart=0\nend=2\n')
    (stage / '0..2').write_bytes(b'bad plan')
    for arg, out in [('0..2.toml', 'dotted'), ('0..2', 'ticks')]:
        cli(console, stage, env, f'{replay} --audio {arg} --out {out}')
    audio = json.loads((stage / 'dotted/report.json').read_bytes())['audio']
    assert audio['plan_sha256'] == digest((stage / '0..2.toml').read_bytes())
    assert (stage / 'dotted/mix.wav').read_bytes() == (stage / 'ticks/mix.wav').read_bytes()
    refused = cli(console, stage, env, f'{replay} --audio ../mix.toml --out parent', 2)
    assert b'unsafe_path (audio)' in refused.stderr and b'bare file name' in refused.stderr
    plan = root / 'band/encore.toml'
    plan.write_bytes(plan.read_bytes().replace(b'1355,11', b'1356,11'))
    assert b'audio_mismatch' in run('test band', 1).stdout
    # A full local roster still needs only one shared Cue screen.
    manifest = root / 'band/ax.toml'
    manifest.write_bytes(manifest.read_bytes().replace(b'[[2,1,1]]', b'[[16]]'))
    seats = json.loads((root / 'band/session.json').read_bytes())
    seats.update(player_count=16, slots=list(range(1, 17)), teams=[None]*16, starting_saves=[None]*16)
    (root / 'seats.json').write_text(json.dumps(seats))
    run('export band band.axrom')
    cli(console, root, env, 'draw band.axrom --session seats.json --ticks 2 --neutral --out band-view')
    shared, = json.loads((root / 'band-view/report.json').read_bytes())['views']
    assert shared['shared']
    check_faults(run, root, console, env)
    check_explore(run, root, console, env)
    run('copy pickup p')
    run('check p stage')
    stage = root / 'stage'
    assert 'generation' not in smoke('stage')['limits']
    command = 'run game.axrom --session session.json --ticks 1 --neutral --out first'
    run(['export', 'p', 'stage/Dusk ROAD.axrom'])
    assert (stage / 'Dusk ROAD.axrom').read_bytes() == (stage / 'game.axrom').read_bytes()
    session_data = json.loads((stage / 'session.json').read_bytes())
    (stage / 'empty.json').write_text(json.dumps(dict(session_data, teams=[])))
    for mode, caps in [('run', ['cpu_game']), ('draw', ['cpu_game', 'draw_rects'])]:
        for bad in (True, False):
            out = mode + ('-bad' if bad else '-ok')
            session = 'empty.json' if bad else 'session.json'
            cli(console, stage, env, [mode, 'Dusk ROAD.axrom', '--session', session, '--ticks', '1',
                                      '--neutral', '--out', out], 2 if bad else 0)
            receipt = stage / out / 'report.json'
            assert receipt.stat().st_size <= 65536
            r = json.loads(receipt.read_bytes())
            assert r['identity']['player_sha256'] == hashes[console.name]
            assert r['identity']['required'] == caps
            assert r['identity']['effective'] == (['cpu_game'] if bad else caps)
            assert r['partial'] == bad and r['initialized'] != bad
            assert r['forward'] == (0 if bad else 1)
            assert bool(r.get('views')) == (mode == 'draw' and not bad)
            if bad:
                assert (r['reason'], r['field']) == ('invalid_roster', 'session.teams')
                assert 'Expected 2, got 0.' in r['detail'] and r['result'] is None
    cli(console, stage, env, command)
    assert (stage / 'first/report.json').read_bytes() == (stage / 'run-ok/report.json').read_bytes()
    for index, (name, rule) in enumerate([('NuL .axrom', b'reserved device'), (' leading.axrom', b'start with'),
                                          ('trailing.axrom ', b'end with a space'), ('a:b.axrom', b'ASCII')]):
        args = command.split()
        args[1], args[-1] = name, f'bad-leaf{index}'
        error = cli(console, stage, env, args, 2).stderr
        assert b'unsafe_path (rom)' in error and rule in error
    for index, name in enumerate(('./session.json', r'.\session.json', 'sub/session.json')):
        out = f'path{index}'
        bad = command.replace('session.json', name).replace('first', out)
        refused = cli(console, stage, env, bad, 2)
        assert b'unsafe_path (session)' in refused.stderr and b'bare file name' in refused.stderr
        assert json.loads((stage / out / 'report.json').read_bytes())['reason'] == 'unsafe_path'
    whole = command.replace('--ticks 1', '--ticks 36000').replace('first', 'whole')
    cli(console, stage, env, whole)
    finished = json.loads((stage / 'whole/report.json').read_bytes())
    assert finished['forward'] == 36000 and finished['last_confirmed'] == 35999
    excess = command.replace('--ticks 1', '--ticks 65536').replace('first', 'excess')
    failure = cli(console, stage, env, excess, 2)
    assert b'tick_range' in failure.stderr and b'1-65535' in failure.stderr and b'launcher' in failure.stderr
    run('try queries sensor')
    assert smoke('sensor')['result']['outcome']['values'] == {'1': 126, '2': 3}
    assert passed(run('test sensor').stdout, b'lanes')
    spec = root / 'sensor/tests.json'
    saved = spec.read_bytes()
    suite_data = json.loads(saved)
    case, = suite_data['scenarios']
    expect = case['expect']
    positional = [1, 2, 13, [126, 3]]
    before = set(root.glob('ax-test-*'))
    for bad in ([1, ['move'], [case]],
                dict(suite_data, scenarios=[['lanes', 14, [0, 0], [], None, expect]]),
                dict(suite_data, scenarios=[dict(case, expect=positional)])):
        spec.write_text(json.dumps(bad))
        error = run('test sensor', 1).stderr
        assert b'tests.json' in error and b'object' in error and b'line' in error
    for key in ('buttons', 'held', 'scores'):
        for field in (key, 'unknown'):
            token = f'"{key}":'
            spec.write_text(json.dumps(suite_data).replace(token, f'"{field}": [], {token}'))
            assert field.encode() in run('test sensor', 1).stderr
    for name, rule in [('', b'128'), ('x' * 129, b'128'), ('a/b', b'ASCII'), ('a b', b'ASCII'), ('lanes', b'duplicate')]:
        spec.write_text(json.dumps(dict(suite_data, scenarios=[case, dict(case, name=name)])))
        error = run('test sensor --scenario lanes', 1).stderr
        assert b'scenarios[1]' in error and rule in error
    assert set(root.glob('ax-test-*')) == before

    labels = ['aux', 'aux.run', 'x' * 128]
    cases = [dict(case, name=name) for name in labels]
    spec.write_text(json.dumps(dict(suite_data, scenarios=cases), sort_keys=True))
    whole = run('test sensor').stdout
    stage, = set(root.glob('ax-test-*')) - before
    # Keep the full inputs for the direct Console checks after the individual cases.
    stage = stage.rename(root / 'saved-sensor-suite')
    for i, name in enumerate(labels):
        assert passed(whole, name.encode())
        selected = run(f'test sensor --scenario {name}').stdout
        assert passed(selected, name.encode()) and selected.count(b' passed: ') == 1
        assert f'case-{i}'.encode() in selected
    for name, reason in [('aux', b'reserved'), ('aux.run', b'reserved'),
                         ('a/b', b'ASCII'), ('x' * 129, b'128')]:
        before = set(root.iterdir())
        error = run(f'copy queries {name}', 1).stderr
        assert b'folder name' in error and reason in error and set(root.iterdir()) == before
    run(f'copy queries {labels[2]}')
    assert b'already exists' in run(f'copy queries {labels[2]}', 1).stderr
    assert b'lanes' in run('test sensor --scenario lanes', 1).stderr
    spec.write_bytes(saved)

    args = 'run game.axrom --session session.json --ticks 14 --input-schema schema.json --inputs inputs-0.bin --expect direct.json --out'
    for data, code, folder in [(positional, 2, 'array'), (expect, 0, 'named')]:
        (stage / 'direct.json').write_text(json.dumps(data, sort_keys=True))
        p = sp.run([console, *args.split(), folder], cwd=stage, env=env, capture_output=True, timeout=45)
        assert p.returncode == code and not p.stdout, p
        report = json.loads((stage / folder / 'report.json').read_bytes())
        if code:
            assert not report['initialized'] and (report['reason'], report['field']) == ('invalid_json', 'expect')
        else:
            assert report['result']['outcome']['values'] == {'1': 126, '2': 3}

    before = set(root.glob('ax-test-*'))
    reader, writer = os.pipe()
    os.close(reader)
    with os.fdopen(writer, 'wb') as broken:
        p = sp.run([kit, 'test', 'sensor'], cwd=root, env=env, timeout=45,
                   stdin=sp.DEVNULL, stdout=broken, stderr=sp.PIPE)
    assert p.returncode == 1 and b'write test output' in p.stderr and b'ax-console' not in p.stderr, p
    failed, = set(root.glob('ax-test-*')) - before
    assert failed.name.encode() in p.stderr and not (failed / 'inputs-0.bin').exists()
    assert passed(run('test sensor').stdout, b'lanes')
    assert not failed.exists()
    check_load_material(run, root, smoke)
    run('copy room catalog')
    catalog = root / 'catalog'
    with wave.open(str(catalog / 'note.wav'), 'wb') as note:
        note.setparams((1, 2, 48000, 0, 'NONE', ''))
        note.writeframes(bytes(96000))
    with (catalog / 'ax.toml').open('a') as manifest:
        manifest.write('\n[streams]\n')
        for name in ('a', 'b'):
            manifest.write(name + "={source='note.wav',usage='music'}\n")
    ledger = json.loads(run('export catalog staged.axrom --workshop').stdout)
    assert ledger['total'] == (root / 'staged.axrom').stat().st_size
    streams = ledger['streams']
    assert 'alias=a' in streams and 'streams original=96044 ' in streams
    owner, alias = [dict(field.split('=') for field in line.split()[2:])
                    for line in streams.splitlines() if line.startswith('opus note.wav ')]
    assert owner['source_bytes'] == alias['source_bytes'] == '96044'
    assert owner['compiled_bytes'] == alias['compiled_bytes'] == str(int(owner['packets']) + int(owner['index']))
    assert alias['original'] == alias['packets'] == alias['index'] == '0'
    assert ledger['sizes']['globe'].startswith(f"Source {(catalog / 'globe/mesh.json').stat().st_size}   Compiled 426")
    run('export catalog ordinary.axrom')
    assert (root / 'ordinary.axrom').read_bytes() == (root / 'staged.axrom').read_bytes()
    # The five sheets decode to 16 MiB plus directory bytes. Zstd makes
    # them fit. With less compressible art one row still decides admission.
    run('copy room atlas')
    atlas = root / 'atlas'
    run('export atlas plain.axrom')
    room = (root / 'plain.axrom').stat().st_size
    with (atlas / 'ax.toml').open('a') as manifest:
        manifest.write('\n[atlases]\n')
        heights = {3:1024, 4:896, 5:960, 6:960}
        for i, rows in heights.items():
            (atlas / f'sheet{i}.png').write_bytes(png(None, (1024, rows), filtered=bytes(4097 * rows)))
            manifest.write(f'{i}="sheet{i}.png"\n')
        manifest.write('7="last.png"\n')
    image = atlas / 'last.png'
    kept = refused = None
    for width, height, code in [(1024, 256, 0), (65536, 1, 1), (2048, 2048, 1), (2048, 2047, 0)]:
        rng = Random(7)
        pixels = (b''.join(b'\0' + rng.randbytes(4 * width) for _ in range(height))
                  if width == 2048 else bytes((4 * width + 1) * height))
        image.write_bytes(png(None, (width, height), filtered=pixels))
        ordinary = run('export atlas kept.axrom', code)
        staged = run('export atlas staged.axrom --workshop', code).stdout
        if code:
            assert kept == (root / 'kept.axrom').read_bytes() == (root / 'staged.axrom').read_bytes()
        if width == 65536:
            assert not ordinary.stdout and ordinary.stderr == b'ax-devkit: ' + staged + b'\n', ordinary
            assert b'final=' not in staged and staged.startswith(b'7: reduce atlas dimensions.\n')
            assert b'65536x1' in staged and b'over=' not in staged, staged
            report = project = staged
        else:
            report = ordinary.stdout
            project = staged if code else json.loads(staged)['report'].encode()
            block = next(line for line in report.splitlines() if line.startswith(b'atlases rgba8 '))
            stored = int(block.split()[2].split(b'=')[1])
            decoded = 5 * 12 + (1024 * sum(heights.values()) + width * height) * 4
            assert f'resident={decoded} planned_gpu={decoded - 60}'.encode() in block
            final = room + 4 + stored
            remaining = (16 << 20) - final
            balance = f'over={-remaining}' if code else f'remaining={remaining}'
            total = f'final={final} {balance}'.encode()
            assert total in report.splitlines() and total in project.splitlines(), (total, report, project)
            budget = staged if code else json.loads(staged)['budget'].encode()
            chart = [line for line in budget.splitlines() if b' [' in line and b'] ' in line and line.endswith(b' B')]
            assert chart[0].startswith(b'ROM size [') and chart[0].endswith(f'] {final} / {16 << 20} B'.encode())
            assert chart[-1].startswith(b'Container [') and sum(int(line.split()[-2]) for line in chart[1:]) == final
            assert all(line in report.splitlines() for line in chart)
            if width == 2048:
                assert b'largest sheet last.png' in budget
                assert any(line.startswith(b'Atlases [') and int(line.split()[-2]) == stored for line in chart)
            if code:
                refused = final
                assert remaining < 0 and b'reduce atlas dimensions' in project
                assert b'reduce atlas dimensions' in report, report
                before = set(root.glob('ax-test-*'))
                rejected = run('test atlas', 1)
                assert rejected.stdout.strip() == report.strip() and b'packaged cartridge' in rejected.stderr
                assert set(root.glob('ax-test-*')) == before
            else:
                kept = (root / 'kept.axrom').read_bytes()
                assert remaining >= 0 and len(kept) == final and kept == (root / 'staged.axrom').read_bytes()
                info = json.loads(run('inspect rom kept.axrom').stdout)['atlas_block']
                assert (info['stored'], info['decoded']) == (stored, decoded)
        for i in range(7 if width == 65536 else 3, 8):
            name = f'sheet{i}.png' if i < 7 else 'last.png'
            original = (atlas / name).stat().st_size
            compiled = 1024 * heights[i] * 4 if i < 7 else width * height * 4
            row = f'atlas {name} id={i} original={original} compiled={compiled} stored=shared'.encode()
            assert row in report.splitlines() and row in project.splitlines(), (row, report, project)
    assert refused is not None and kept is not None and refused - len(kept) == 8195
    check_properties(run, root, console, env)
    run('copy pickup original')
    run('copy pickup edited')
    # The offline editor input must match the kit and never enter a cartridge.
    types = run('types').stdout
    assert types == (install.parent / 'docs/ax-game.d.luau').read_bytes() == Path('docs/ax-game.d.luau').read_bytes()
    (root / 'edited/ax-game.d.luau').write_bytes(types)
    run('export edited with-types.axrom')
    prior = set(root.glob('ax-test-*'))
    suite = run('test original').stdout
    staged, = set(root.glob('ax-test-*')) - prior
    assert passed(suite, b'tie') and passed(suite, b'second')
    assert passed(suite, b'late') and passed(suite, b'opening')
    # Only late declares frames. The ordinary run leaves that plan unopened.
    frame_hint = b'Frame plan skipped. Use --capture or turn on Frames in Workshop.'
    assert suite.count(frame_hint) == 1, suite
    # Ordinary scenarios exercise a real correction without a replay block.
    assert suite.count(b'rollback verified') == 4
    assert b'--paced' not in suite
    for i in (0, 1):
        local, corrected = [json.loads((staged / f'{tag}-{i}/report.json').read_bytes())
                            for tag in ('case', 'corrected')]
        assert local['restores'] == 0 and corrected['restores'] == 1
        assert local['limits']['draw_tick'] == 0 and len(local['limits']['draw_breakdown']) == 2
        assert 'draw_breakdown' not in corrected['limits']
        assert corrected['resimulated'] == corrected['max_depth'] == 2
        assert local['result'] == corrected['result']
        assert local['identity']['paced'] is corrected['identity']['paced'] is False
        inputs = digest((staged / f'inputs-{i}.bin').read_bytes())
        assert inputs == local['confirmed_inputs_sha256'] == corrected['confirmed_inputs_sha256']
    # An explicit correction already does this work.
    assert not (staged / 'corrected-2').exists()
    late = json.loads((staged / 'case-2/report.json').read_bytes())
    assert (late['restores'], late['max_depth'], late['resimulated'], late['stalls']) == (1, 2, 2, 1)
    assert (staged / 'inputs-2.bin').read_bytes() == recording([(179, 3), (1, 2), (1, 0), (1, 3), (1, 0)])
    print('late', late['identity'], late['trace_sha256'])
    late_trace = pickup_recording(staged / 'case-2.axr', late)
    assert late['identity']['player_sha256'] == hashes[console.name]
    assert late['identity']['rom_sha256'] == digest((staged / 'game.axrom').read_bytes())
    assert (root / 'with-types.axrom').read_bytes() == (staged / 'game.axrom').read_bytes()
    for tick, x in [(181, 20), (178, 79), (179, 79)]:
        name = f'seek-{tick}'
        p = sp.run([console, 'run', 'game.axrom', '--replay', 'case-2.axr', '--inspect',
                    f'confirmed:{tick}', '--watch', 'x.1', '--out', name], cwd=staged,
                   env=env, capture_output=True, timeout=45)
        assert p.returncode == 0 and not p.stdout and not p.stderr, p
        report = json.loads((staged / name / 'report.json').read_bytes())
        assert report['inspection'] == dict(tick=tick, watch='x.1', value=x,
                                             result=late['result'] if tick >= 179 else None)
        assert report['artifacts'] == [] and report['identity'] == late['identity']

    spec = root / 'edited/tests.json'
    saved = spec.read_bytes()
    stale = json.loads(saved)
    stale['scenarios'][2]['replay']['checks'][-1][0] = 4095
    spec.write_text(json.dumps(stale))
    prior = set(root.glob('ax-test-*'))
    error = run('test edited --scenario late', 1).stderr
    assert b'scenarios[2].replay.checks[5][0]' in error and b'0 through 182' in error
    assert set(root.glob('ax-test-*')) == prior
    # Play the same match locally. Only the delivery schedule changes.
    local = json.loads(saved)
    plan = local['scenarios'][2]['replay']
    for key in ('remote', 'from', 'depth', 'stalls'):
        del plan[key]
    # Other long holds count for source validation, never for selected input staging.
    local['scenarios'].extend(dict(local['scenarios'][0], name=f'other-{i}', ticks=65535)
                              for i in range(29))
    spec.write_bytes(json.dumps(local).encode().ljust((256 << 10) + 1))
    prior = set(root.glob('ax-test-*'))
    output = run('test edited --scenario late --paced').stdout
    assert passed(output, b'late')
    commands = [line for line in output.splitlines() if b': ax-console run ' in line]
    assert len(commands) == 4 and sum(line.startswith(b'Reproduce:') for line in commands) == 1
    assert all(line.split().count(b'--paced') == 1 for line in commands)
    local_run, = set(root.glob('ax-test-*')) - prior
    for tag in ('case', 'replay'):
        result = json.loads((local_run / f'{tag}-2/report.json').read_bytes())
        assert result['identity']['roster'] == 'local' and result['restores'] == 0
        assert result['identity']['paced'] is True
        assert result['trace_sha256'] == late['trace_sha256']
    corrected = json.loads((local_run / 'corrected-2/report.json').read_bytes())
    assert corrected['restores'] == corrected['resimulated'] == 1
    assert corrected['identity']['paced'] is True
    assert corrected['trace_sha256'] == late['trace_sha256']
    assert len(list(local_run.glob('inputs-*.bin'))) == 1
    # A final-tick change cannot arrive late without inventing another update.
    last = dict(name='last', ticks=2, held=[0, 0], changes=[[1, [1, 1]]],
                replay=dict(watches=[['pickup', None]], checks=[[1, [80]]]))
    spec.write_text(json.dumps(dict(local, scenarios=[last])))
    output = run('test edited').stdout
    assert b'rollback not exercised' in output and b'rollback verified' not in output
    last.update(held=[0], changes=[])
    spec.write_text(json.dumps(dict(local, scenarios=[last])))
    assert b'session.json player_count is 2' in run('test edited', 1).stderr
    # The opening must still be in play. Extending that assertion past
    # the actual finish must fail even if all watched positions match.
    unfinished = json.loads(saved)
    del unfinished['scenarios'][2]['expect']
    spec.write_text(json.dumps(unfinished))
    assert b'late failed: tick 179: result_mismatch' in run('test edited --scenario late', 1).stdout
    del unfinished['scenarios'][0]['expect']
    spec.write_text(json.dumps(unfinished))
    assert b'supply expect' in run('test edited', 1).stderr
    # Same game, release and reset. Delay 100 and 150 ms at 120 Hz.
    long = json.loads(saved)
    scenario = long['scenarios'][2]
    scenario['ticks'] = 199
    trace = None
    previous = local_run
    for depth, stalls in [(12, 0), (17, 1)]:
        scenario['replay'].update(depth=depth, stalls=stalls)
        spec.write_text(json.dumps(long))
        prior = set(root.glob('ax-test-*'))
        assert passed(run('test edited --scenario late').stdout, b'late')
        stage, = set(root.glob('ax-test-*')) - prior
        assert not previous.exists() and staged.is_dir()
        previous = stage
        for kind in ('case', 'replay', 'straight'):
            result = json.loads((stage / f'{kind}-2/report.json').read_bytes())
            assert result['limits']['timeout_seconds'] == 60
            assert result['identity']['prediction_window'] == depth + 1
            assert (result['max_depth'], result['stalls']) == (
                (0, 0) if kind == 'straight' else (depth, stalls))
            trace = trace or result['trace_sha256']
            assert trace == result['trace_sha256'] and result['result'] == late['result']
    # Start the same Pickup race after the old step and watch history ceilings.
    lead = 8192
    scenario['ticks'] += lead
    scenario['changes'] = [[lead, scenario['held']]] + [[t + lead, v] for t, v in scenario['changes']]
    scenario['held'] = [0, 0]
    scenario['expect']['tick'] += lead
    scenario['replay']['from'] += lead
    for row in scenario['replay']['checks']:
        row[0] += lead
    spec.write_text(json.dumps(long))
    prior = set(root.glob('ax-test-*'))
    assert passed(run('test edited --scenario late').stdout, b'late')
    stage, = set(root.glob('ax-test-*')) - prior
    assert not previous.exists() and staged.is_dir()
    previous = stage
    reports = {kind: json.loads((stage / f'{kind}-2/report.json').read_bytes())
               for kind in ('case', 'replay', 'straight')}
    assert all(r['limits']['timeout_seconds'] == 96 for r in reports.values())
    final = reports['replay']
    assert final['max_depth'] == 17 and final['last_confirmed'] == lead + 198
    assert final['result'] == dict(late['result'], tick=lead + 179)
    scenario['replay']['depth'] = 18
    spec.write_text(json.dumps(long))
    prior = set(root.glob('ax-test-*'))
    assert b'19-tick prediction window, maximum 18' in run('test edited --scenario late', 1).stderr
    assert set(root.glob('ax-test-*')) == prior

    # A wrong watched reset and a wrong correction depth must both travel
    # with the recording, independent of the actual rows and work totals.
    for case in ('reset', 'depth'):
        wrong = json.loads(saved)
        plan = wrong['scenarios'][2]['replay']
        if case == 'reset':
            plan['checks'][4][1][0] = 21
        else:
            plan['from'] = 178  # First delayed sample matches prediction.
        spec.write_text(json.dumps(wrong))
        prior = set(root.glob('ax-test-*'))
        failure = run('test edited --scenario late', 1).stdout
        failed, = set(root.glob('ax-test-*')) - prior
        assert not previous.exists() and staged.is_dir()
        previous = failed
        recorded = json.loads((failed / 'case-2/report.json').read_bytes())
        assert recorded['exit'] == 1 and not recorded['partial']
        diff = recorded['first_difference']
        if case == 'reset':
            assert b'late failed: tick 181:' in failure
            assert diff == dict(tick=181, watch='x.1', expected=21, actual=20)
        else:
            assert b'late failed: tick 182:' in failure
            assert b'"max_depth":2' in failure and b'"max_depth":1' in failure
            assert diff['expected']['max_depth'] == 2 and diff['actual']['max_depth'] == 1
        detached = root / case
        detached.mkdir()
        for name in ('game.axrom', 'case-2.axr'):
            shutil.copyfile(failed / name, detached / name)
        for exe, code, name in [(console, 1, 'same'), (debug_console, 2, 'other')]:
            p = sp.run([exe, 'run', 'game.axrom', '--replay', 'case-2.axr', '--out', name],
                       cwd=detached, env=env, capture_output=True, timeout=45)
            assert p.returncode == code and not p.stdout and p.stderr, p
            report = json.loads((detached / name / 'report.json').read_bytes())
            if code == 1:
                assert report['first_difference'] == diff
                assert not report['partial'] and report['last_confirmed'] == 182
            else:
                assert not report['initialized'] and report['reason'] == 'identity_mismatch'
                assert report['first_difference'] is None
                expected = f"player_sha256 recorded {late['identity']['player_sha256']}, current {digest(exe.read_bytes())}"
                assert expected in report['detail'] and report['detail'].encode() in p.stderr
                assert 'rom_sha256' not in report['detail']
    stalled = json.loads(saved)
    stalled['scenarios'][2]['replay']['stalls'] = 32
    spec.write_text(json.dumps(stalled))
    failure = run('test edited --scenario late', 1).stdout
    assert b'late failed: tick 181: stall_limit' in failure
    assert frame_hint not in failure
    spec.write_bytes(saved)
    entry = root / 'edited/main.luau'
    source = entry.read_bytes()
    # Keep the delayed input and watched scores, change only the declared result.
    teams = json.loads(saved)
    outcome = teams['scenarios'][2]['expect']
    del outcome['scores']
    outcome.update(teams=True, winners=[2, 1])
    entry.write_bytes(source.replace(b'{scores = duel.score}', b'{teams = true, winners = {1, 2}}'))
    spec.write_text(json.dumps(teams))
    output = run('test edited --scenario late').stdout
    assert passed(output, b'late') and b'rollback verified' in output
    outcome['winners'] = [2]
    spec.write_text(json.dumps(teams))
    assert b'late failed: tick 179: result_mismatch' in run('test edited --scenario late', 1).stdout
    spec.write_bytes(saved)
    entry.write_bytes(source.replace(b'local function update()', b'local function update() assert(false)'))
    assert b'late failed: tick 0: guest_error' in run('test edited --scenario late', 1).stdout
    # Fail only the second view of the corrected first tick. Neither
    # prediction nor the later live state has this remote press count.
    delayed = json.loads(saved)
    delayed['scenarios'][0]['replay'] = {
        'remote': 1, 'from': 0, 'depth': 2, 'stalls': 1, 'watches': [['ticks', 1]], 'checks': [[0, [1]]],
    }
    spec.write_text(json.dumps(delayed))
    entry.write_bytes(source.replace(b'local s = view.sample',
                                     b'local s = view.sample\n    assert(view.slot ~= 2 or s.ticks[1] ~= 1)'))
    failure = run('test edited --scenario tie', 1).stdout
    assert b'main.luau:' in failure and b'draw tick 0, view 2' in failure, failure
    entry.write_bytes(source.replace(b'local view = ax.view()',
                                     b'local view = ax.view(if ax.view().slot == 2 then "grid" else "split")'))
    failure = run('test edited --scenario tie', 1).stdout
    assert b'draw tick 0, view 2: Use the same ax.view layout' in failure, failure
    entry.write_bytes(source)
    assert passed(run('test edited --scenario tie').stdout, b'tie')
    spec.write_bytes(saved)
    mesh = root / 'edited/mesh.json'
    original_mesh = mesh.read_bytes()
    decimal = json.loads(original_mesh)
    decimal['positions'][-1][2] = 0.231
    mesh.write_text(json.dumps(decimal))
    assert passed(run('test edited --scenario late').stdout, b'late')
    mesh.write_bytes(original_mesh)
    assert passed(run('test edited --scenario late').stdout, b'late')
    run('test original --scenario missing', 1)
    for project, name, other in [('sensor', 'lanes', 'two-lanes'), ('edited', 'second', 'millisecond')]:
        spec = root / project / 'tests.json'
        saved = spec.read_bytes()
        cases = json.loads(saved)
        next(c for c in cases['scenarios'] if c['name'] == name)['name'] = other
        spec.write_text(json.dumps(cases))
        renamed = run(f'test {project}').stdout
        assert passed(renamed, other.encode()) and not passed(renamed, name.encode())
        assert b'scenario not found' in run(f'test {project} --scenario {name}', 1).stderr
        spec.write_bytes(saved)
        assert passed(run(f'test {project} --scenario {name}').stdout, name.encode())
    for request in ('test original --scenario tie --capture', 'test sensor --capture'):
        assert b'unsupported' in run(request, 1).stderr
    frames = root / 'edited/frames.json'
    request = frames.read_bytes()
    assert request == Path('examples/pickup/frames.json').read_bytes()
    frames.write_bytes(b'{}')
    assert b'frames.json:' in run('test edited --capture', 1).stderr
    assert b'frames.json:' in run('test edited --capture --scenario late', 1).stderr
    sequence = [dict(at=f'confirmed:{t}', pixels=[]) for t in range(32)]
    frames.write_text(json.dumps(dict(json.loads(request), frames=sequence)))
    msg = run('test edited --capture --scenario late', 1).stderr
    assert b'frames.json:' in msg and b'32 frames' in msg and b'65536-byte report' in msg
    frames.write_text(json.dumps(dict(json.loads(request), size=[4097,2160])))
    msg = run('test edited --capture --scenario late', 1).stderr
    assert b'frames.json:' in msg and b'4097x2160' in msg and b'4096 pixels per axis' in msg
    output = run('test edited --scenario late').stdout
    assert passed(output, b'late') and frame_hint in output, output
    frames.write_bytes(request)
    entry = root / 'edited/main.luau'
    original = entry.read_bytes()
    assert original == Path('examples/pickup/round.luau').read_bytes()
    assert original.count(b'local reward = 1') == 1
    run('check original first')
    assert smoke('first')['result'] is None
    good = (root / 'first/receipt/report.json').read_bytes()
    entry.write_bytes(original.replace(b'local reward = 1', b'local reward = )'))
    assert b'main.luau:2:' in run('check edited retry', 1).stderr
    assert not (root / 'retry').exists()
    entry.write_bytes(original.replace(b'local reward = 1', b'local reward = 2'))
    command = 'test edited --scenario tie'
    mismatch = run(command, 1).stdout
    assert b'result_mismatch' in mismatch and b'expected' in mismatch and b'actual' in mismatch
    entry.write_bytes(original)
    recovered = run(command).stdout
    assert passed(recovered, b'tie') and not passed(recovered, b'second')
    spec = root / 'edited/tests.json'
    saved = spec.read_bytes()
    suite = json.loads(saved)
    suite['scenarios'][0]['expect']['tick'] = 178
    spec.write_text(json.dumps(suite))
    failure = run('test edited', 1).stdout
    assert b'tie failed: tick 178:' in failure and b'"actual":null' in failure and b'second ' not in failure
    suite['scenarios'][0].update(ticks=181)
    suite['scenarios'][0]['expect']['tick'] = 180
    spec.write_text(json.dumps(suite))
    failure = run('test edited', 1).stdout
    assert b'tie failed: tick 179:' in failure and b'"expected":null' in failure and b'second ' not in failure
    spec.write_bytes(saved)
    assert passed(run('test edited').stdout, b'second')
    entry.write_bytes(original.replace(b'local reward = 1', b'local reward = 2'))
    run('check edited first', 1)
    assert (root / 'first/receipt/report.json').read_bytes() == good
    run('check edited retry')
    assert smoke('retry')['result'] is None
    check_files(install, hashes)

    # Separate the applications before author-only exports and Console-only play.
    play = root / 'offline'
    play.mkdir()
    exe = console.rename(play / console.name)
    assert b'matching ax-console' in run('check edited missing-kit-peer', 1).stderr
    assert not (root / 'missing-kit-peer/receipt').exists()
    with (play / 'oversize.axrom').open('wb') as f:
        f.truncate(16_777_217)
    refused = run('inspect rom offline/oversize.axrom', 1)
    assert not refused.stdout and b'exceeds 16777216' in refused.stderr
    for name in ('session.json', 'schema.json', 'inputs-0.bin'):
        (staged / name).rename(play / name)
    inputs = (play / 'inputs-0.bin').read_bytes()
    assert inputs == recording([(180, 3)])
    assert (play / 'session.json').read_bytes() == (root / 'original/session.json').read_bytes()
    for project, check_dir, points in [('edited', 'retry', 2), ('original', 'first', 1)]:
        run(f'export {project} {project}.axrom')
        rom = (root / (project + '.axrom')).rename(play / (project + '.axrom'))
        data = rom.read_bytes()
        assert data == (root / check_dir / 'game.axrom').read_bytes()
        view = json.loads(run(f'inspect rom offline/{rom.name}').stdout)
        assert view['packaged'] == len(data) and view['mesh']['id'] == 'pickup'
        assert rom.read_bytes() == data
        expectation = json.loads((staged / 'expect-0.json').read_bytes())
        assert expectation == dict(version=1, seed=2, tick=179, scores=[1, 0])
        expectation['scores'][0] = points
        (play / 'expect.json').write_text(json.dumps(expectation))
        args = '--session session.json --ticks 180 --input-schema schema.json --inputs inputs-0.bin --expect expect.json --out'
        p = sp.run([exe, 'run', rom.name, *args.split(), project], cwd=play, env=env,
                   stdin=sp.DEVNULL, capture_output=True, timeout=45)
        assert p.returncode == 0 and not p.stdout and not p.stderr, p
        report = json.loads((play / project / 'report.json').read_bytes())
        assert report['exit'] == 0 and not report['partial'] and report['last_confirmed'] == 179
        assert report['first_difference'] is None and 'graphics' not in report
        assert report['identity']['expect_sha256'] == digest((play / 'expect.json').read_bytes())
        identity = report['identity']
        assert identity['required'] == identity['effective'] == ['cpu_game']
        assert identity['player_sha256'] == hashes[exe.name] and identity['rom_sha256'] == digest(data)
        assert identity['inputs_sha256'] == digest(inputs)
        print(project, 'Console', p.returncode, digest(data), report['result'])
    assert (root / 'original/main.luau').read_bytes() == original
    exe.rename(console)
    check_files(install, hashes)
    return late_trace


def check_devkit(install, root, env, debug_console):
    kit = root / ('ax-devkit' + SUFFIX)
    console = root / ('ax-console' + SUFFIX)
    shutil.copy2(install / kit.name, kit)
    # A real Console on PATH and in the project must not rescue a missing sibling.
    project = root / 'source'
    isolated = dict(env, PATH=str(project))

    def run(args, code=0):
        return cli(kit, root, isolated, args, code)

    assert b'export PROJECT_DIR' in run('examples').stdout
    run('copy queries source')
    shutil.copy2(install / console.name, project / console.name)
    run('export source standalone.axrom')
    rom = root / 'standalone.axrom'
    good = rom.read_bytes()
    for name in ('upper.AXROM', 'mixed.aXrOm'):
        run(f'export source {name}')
        assert name in os.listdir(root) and (root / name).read_bytes() == good
    other = root / 'other.bin'
    run('export source other.bin', 1)
    assert not other.exists()
    other.write_bytes(b'keep')
    run('export source other.bin', 1)
    assert other.read_bytes() == b'keep'
    other.write_bytes(good)
    view = run('inspect rom standalone.axrom').stdout
    assert run('inspect rom other.bin').stdout == view and json.loads(view)['packaged'] == len(good)
    for path, command, label in [
        (rom, 'inspect rom standalone.axrom', b'ROM'),
        (project / 'main.luau', 'export source standalone.axrom', b'main.luau'),
        (project / 'tests.json', 'test source', b'tests.json'),
    ]:
        saved = path.read_bytes()
        path.unlink()
        missing = run(command, 1).stderr
        path.mkdir()
        directory = run(command, 1).stderr
        path.rmdir()
        path.write_bytes(saved)
        assert label in missing and b'os error' in missing and b'regular' not in missing
        assert label in directory and b'regular' in directory
        assert rom.read_bytes() == good and not (root / 'missing').exists()
    assert b'matching ax-console' in run('test source', 1).stderr
    assert b'matching ax-console' in run('check source missing', 1).stderr
    assert not (root / 'missing/receipt').exists()
    # CI builds both profiles. A real but stale sibling must fail before
    # admission, even with valid inputs and a matching Console on PATH.
    assert digest(debug_console.read_bytes()) != digest((install / console.name).read_bytes())
    shutil.copy2(debug_console, console)
    for command in ('try queries', 'check source', 'play source'):
        name = 'mixed-' + command.split()[0]
        failure = run(f'{command} {name}', 1)
        assert b'matching ax-console' in failure.stderr and b'Receipt:' not in failure.stdout
        assert (root / name / 'game.axrom').read_bytes() == rom.read_bytes()
        assert not (root / name / 'receipt').exists()
    shutil.copy2(install / console.name, console)
    run('try queries mixed-try', 1)
    assert not (root / 'mixed-try/receipt').exists()
    run('try queries matched')
    retry = json.loads((root / 'matched/receipt/report.json').read_bytes())
    assert retry['forward'] == 14 and retry['identity']['player_sha256'] == digest(console.read_bytes())
    session = project / 'session.json'
    original = session.read_bytes()
    session.unlink()
    run('check source defaults')
    chosen = json.loads((root / 'defaults/session.json').read_bytes())
    assert chosen['mode'] == 'pickup-duel' and chosen['teams'] == [1, 2] and chosen['seed'] == 0
    assert (root / 'defaults/game.axrom').read_bytes() == good and not session.exists()
    session.mkdir()
    directory = run('check source missing-session', 1).stderr
    assert b'session.json' in directory and b'regular' in directory
    session.rmdir()
    session.write_text(json.dumps(dict(json.loads(original), mode='other')))
    failure = run('check source refused', 1)
    assert b'Console failed' in failure.stderr and b'report.json' in failure.stderr
    refused = json.loads((root / 'refused/receipt/report.json').read_bytes())
    assert refused['exit'] == 2 and not refused['initialized']
    session.write_bytes(original)
    run('check source repaired')
    report = json.loads((root / 'repaired/receipt/report.json').read_bytes())
    assert report['result']['outcome']['values'] == {'1': 126, '2': 3}
    assert report['identity']['player_sha256'] == digest(console.read_bytes())
    assert 'graphics' not in report and report['identity']['rom_sha256'] == digest(rom.read_bytes())
    if WINDOWS:
        image = kit.read_bytes()
        pe = int.from_bytes(image[60:64], 'little')
        assert image[pe:pe+4] == b'PE\0\0' and image[pe+92:pe+94] == b'\x02\0'
        for args, code in [('inspect rom standalone.axrom', 0), ('inspect rom absent.axrom', 1)]:
            assert sp.run([kit, *args.split()], cwd=root, close_fds=True, timeout=15,
                          creationflags=sp.CREATE_NO_WINDOW).returncode == code
            for shell in ('cmd', 'powershell'):
                name = shell + str(code)
                if shell == 'cmd':
                    script = root / 'kit.cmd'
                    script.write_text(f'@start "" /b /wait ".\\ax-devkit.exe" {args} > {name}.out 2> {name}.err\n@exit /b %ERRORLEVEL%\n')
                    call = ['cmd.exe', '/d', '/c', script.name]
                else:
                    call = ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                            f"$p = Start-Process .\\ax-devkit.exe -ArgumentList '{args}' -Wait -PassThru -RedirectStandardOutput {name}.out -RedirectStandardError {name}.err; exit $p.ExitCode"]
                assert sp.run(call, cwd=root, timeout=30).returncode == code
                out, err = [(root / (name + ext)).read_bytes() for ext in ('.out', '.err')]
                assert (not out and b'ax-devkit:' in err) if code else (not err and json.loads(out)['packaged'] == rom.stat().st_size)
                print(shell, args, code, len(out), len(err))


def pickup_recording(path, report):
    header, actions = path.read_bytes().split(b'\n', 1)
    recorded = json.loads(header)
    inputs = digest(actions)
    assert report['confirmed_inputs_sha256'] == inputs
    assert report['last_confirmed'] + 2 == len(recorded['rows'])
    return dict(session=json.loads(recorded['session']), inputs=inputs,
                watches=recorded['plan']['watches'], rows=recorded['rows'], result=report['result'])


def check_races(console, play, env, late):
    """Race the moved cumulative Pickup ROM with both seats or a late start."""
    traces = {'late': late}
    fields = [['pickup', None], ['x', 1], ['x', 2], ['score', 1], ['score', 2]]
    for race, seed, p, held, a, b in [
            ('both', 2, 0, 3, 1, 0), ('wait', 2, 0, 2, 0, 1), ('shift', 1, 1, 3, 1, 0)]:
        samples = recording([(1, 3), (1, held), (1, 0), (1, 3)])
        rows = [[p, p - 2, p + 2, 0, 0], [p, p - 1, p + 1, 0, 0], [p, p - b, p, a, b],
                [p, p - 2, p + 2, a, b], [p, p - 1, p + 1, a, b]]
        session = dict(SESSION, seed=seed)
        plan = dict(version=1, remote=None, arrivals=[], watches=fields, checks=list(enumerate(rows[1:])))
        (play / 'race.json').write_text(json.dumps(session))
        (play / 'plan.json').write_text(json.dumps(plan))
        (play / 'race.bin').write_bytes(samples)
        args = 'game.axrom --session race.json --ticks 4 --input-schema move.json --inputs race.bin'
        for mode, flags in [('straight', ''), ('repeat', ''), ('paced', ' --paced')]:
            out = f'{race}-{mode}'
            cli(console, play, env, f'run {args} --record plan.json{flags} --out {out}')
            report = json.loads((play / out / 'report.json').read_bytes())
            trace = pickup_recording(play / out / 'run.axr', report)
            assert trace['session'] == session and trace['inputs'] == digest(samples)
            assert trace['watches'] == fields and trace['rows'] == rows
            assert report['last_confirmed'] == 3 and report['result']['tick'] == 1
            assert report['result']['outcome']['values'] == {'1': a, '2': b}
            assert report['trace_sha256'] == digest(json.dumps(rows, separators=(',', ':')).encode())
            if mode == 'straight':
                traces[race] = trace
            else:
                assert trace == traces[race]
        cli(console, play, env, f'draw {args} --paced --out {race}-views')
        drawn = json.loads((play / f'{race}-views/report.json').read_bytes())
        assert drawn['result'] == traces[race]['result']
        assert [v['slot'] for v in drawn['views']] == [1, 2]
        for view in drawn['views']:
            assert [r[0] for r in view['rects'][:3]] == [80 + 12 * n for n in rows[-1][:3]]
            assert [r[2] for r in view['rects'][3:]] == [1 + 8 * a, 1 + 8 * b]
    if path := os.environ.get('AX_PICKUP_TRACE'):
        with Path(path).open('xb') as f:
            f.write(json.dumps(traces, sort_keys=True, indent=2).encode() + b'\n')


def check(bin_dir, root, revision):
    data = metadata()
    check_bins(data)
    assert bin_dir == Path(data['target_directory']).resolve() / 'release'
    assert not root.resolve().is_relative_to(Path(data['workspace_root']).resolve())
    env = dict(os.environ, PATH='')
    for key in ('DISPLAY', 'WAYLAND_DISPLAY'):
        env.pop(key, None)
    hashes = stage_pair(bin_dir, root, revision)
    print('Stage', revision, hashes)
    install = root / 'kit/apps'
    debug_console = bin_dir.parent / 'debug' / APPS[0]
    late = check_distribution(install, root, env, hashes, debug_console)
    play = root / 'moved game'
    exe = play / APPS[0]
    if not WINDOWS:
        play.mkdir()
        shutil.copy2(install / exe.name, exe)
    # On Windows this is the standalone download, never a replacement from the kit.
    assert digest(exe.read_bytes()) == hashes[exe.name]
    exporter = install / APPS[1]
    cart = root / 'game.axrom'
    sp.run([exporter, 'export', 'examples/pickup', cart], check=True, timeout=45, stdout=sp.PIPE)
    cart = cart.rename(play / cart.name)
    write_pickup_inputs(play)
    check_races(exe, play, env, late)
    binary, rom = digest(exe.read_bytes()), digest(cart.read_bytes())
    print('Console', binary, 'ROM', rom, 'DevKit', digest(exporter.read_bytes()))
    check_devkit(install, root, env, debug_console)

    def invoke(args, code, stdout=sp.PIPE, stderr=sp.PIPE):
        p = sp.run(args, cwd=play, env=env, timeout=45, stdin=sp.DEVNULL,
                   stdout=stdout, stderr=stderr, start_new_session=not WINDOWS,
                   creationflags=sp.CREATE_NO_WINDOW if WINDOWS else 0)
        assert p.returncode == code and not p.stdout, p
        if stderr == sp.PIPE:
            assert bool(p.stderr) == bool(code) and len(p.stderr) <= 4096, p
        return p.stderr

    def receipt(name, code):
        data = (play / name / 'report.json').read_bytes()
        assert len(data) <= 65536
        r = json.loads(data)
        assert r['exit'] == code and r['partial'] == bool(code)
        print(name, code, r['phase'], r['reason'], r['result'])
        return r

    # Only a lone ROM is graphical. Incomplete commands must never start System.
    for invalid in [['game.axrom', '--session'], ['run', 'game.axrom'], ['draw'], ['unknown']]:
        assert b'usage' in invoke([exe, *invalid], 2)
    worker = [exe, '--ax-compile-worker']
    assert b'usage' in invoke(worker, 2)
    for source, code, reads in [
        (b'return {}', 0, b'\0'),
        (b'return ax.nodes("dock")', 0, b'\0dock\0'),
        (b'local a = ax\nreturn a.nodes("dock")', 0, None),
        (b'return )', 73, None),
    ]:
        p = sp.run(worker, cwd=play, env=dict(env, AX_COMPILER_CHILD='1'),
                   input=source, capture_output=True, timeout=15)
        assert p.returncode == code and not p.stdout, p.returncode
        if code:
            assert not p.stderr
        else:
            frame = p.stderr[:-32]
            assert digest(frame) == p.stderr[-32:].hex()
            size = int.from_bytes(frame[:4], 'little')
            flag = 1 << 31
            assert bool(size & flag) == (reads is not None)
            n = size & (flag - 1)
            if reads is None:
                chunks = frame[4:]
            else:
                assert int.from_bytes(frame[4:6], 'little') == len(reads)
                assert frame[6:6 + len(reads)] == reads
                chunks = frame[6 + len(reads):]
            assert 0 < n < len(chunks)
    if WINDOWS:
        info = sp.STARTUPINFO()
        info.dwFlags |= sp.STARTF_USESHOWWINDOW
        info.wShowWindow = sp.SW_HIDE
        sp.run([sys.executable, '-B', __file__, '--attachment', exe], startupinfo=info,
               creationflags=sp.CREATE_NEW_CONSOLE, stdin=sp.DEVNULL, stdout=sys.stdout,
               stderr=sys.stderr, check=True, timeout=120)
        image = exe.read_bytes()
        pe = int.from_bytes(image[60:64], 'little')
        assert image[pe:pe+4] == b'PE\0\0' and image[pe+92:pe+94] == b'\x02\0'
        # Unlike DEVNULL, don't pass any startup handles to the GUI image.
        assert sp.run([exe, 'unknown'], cwd=play, close_fds=True, timeout=15,
                      creationflags=sp.CREATE_NO_WINDOW).returncode == 2
    with (play / 'err').open('wb') as err:
        invoke([exe, 'unknown'], 2, stderr=err)
    diagnostic = (play / 'err').read_bytes()
    assert diagnostic.startswith(b'Nethercore AX Console: invalid_input: usage')
    with (play / 'out').open('wb') as out:
        assert invoke([exe, 'run'], 2, stdout=out) == diagnostic
    assert not (play / 'out').stat().st_size
    invoke([exe, 'unknown'], 2, sp.DEVNULL, sp.DEVNULL)
    args = 'game.axrom --session session.json --ticks 2 --input-schema move.json --inputs both.bin --out'
    for name, mode in [('cpu', 'run'), ('repeat', 'run'), ('views', 'draw')]:
        invoke([exe, mode, *args.split(), name], 0)
        r = receipt(name, 0)
        pickup_trace(r, binary, rom, mode=mode)
        assert 'graphics' not in r
        if name == 'cpu':
            first = r
        elif name == 'repeat':
            assert r == first

    for code in (0, 2):
        if code:
            (play / 'session.json').write_text(json.dumps(dict(SESSION, mode='other')))
            invoke([exe, 'draw', *args.split(), 'refused'], 2)
            r = receipt('refused', 2)
            assert not r['initialized'] and r['reason'] == 'context_mismatch'
        if WINDOWS:
            for shell in ('cmd', 'powershell'):
                name = shell + str(code)
                command = f'run {args} {name}'
                if shell == 'cmd':
                    script = play / 'wait.cmd'
                    script.write_text(f'@start "" /b /wait ".\\ax-console.exe" {command} 2> {name}.err\n@exit /b %ERRORLEVEL%\n')
                    call = ['cmd.exe', '/d', '/c', script.name]
                else:
                    call = ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                            f"$p = Start-Process .\\ax-console.exe -ArgumentList '{command}' -Wait -PassThru -RedirectStandardError {name}.err; exit $p.ExitCode"]
                invoke(call, code, stderr=sp.DEVNULL)
                report = receipt(name, code)
                error = (play / (name + '.err')).read_bytes()
                assert b'context_mismatch' in error if code else not error
                if code:
                    assert report['reason'] == 'context_mismatch'
                else:
                    assert report == first


if __name__ == '__main__':
    if not __debug__:
        raise RuntimeError('enable assertions')
    if WINDOWS and sys.argv[1:2] == ['--attachment']:
        check_attachment(Path(sys.argv[2]))
        sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('release', type=Path)
    output = parser.add_mutually_exclusive_group()
    output.add_argument('--archives', type=Path, help='retain the tested archives in a new directory')
    output.add_argument('--verify-archives', type=Path, help='recheck the handoff before artifact upload')
    args = parser.parse_args()
    if args.archives or args.verify_archives:
        if sys.platform not in ('win32', 'linux') or platform.machine().lower() not in ('amd64', 'x86_64'):
            parser.error('Dev archives require native Windows or Linux x86_64')
    revision = sp.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
    if os.environ.get('GITHUB_SHA', revision) != revision:
        raise ValueError('checkout does not match the requested revision')
    if args.verify_archives:
        kit_support.verify(args.verify_archives, revision, applications(args.release))
        sys.exit(0)
    with tempfile.TemporaryDirectory(prefix='AX Console ') as directory:
        root = Path(directory)
        check(args.release.resolve(), root, revision)
        if args.archives:
            shutil.copytree(root / 'dev', args.archives)
