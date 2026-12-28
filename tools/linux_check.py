"""Require the shipped Linux Console, headless Lavapipe and the existing offline mix."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from console_check import passed
from direct_check import capture
from pickup_support import digest, release_pair

SPHERE = 'sphere_v1'
MAP = 'presentation::retained_installation'
HOOK = 'presentation::shaders::software_vulkan'
GAME = 'presentation::shaders::game::attached_game'
DRIVER_HELP = 'Install mesa-vulkan-drivers and libvulkan1. Select only the Mesa Lavapipe ICD and check vulkaninfo.'


def check_host():
    if (os.getenv('DISPLAY') or os.getenv('WAYLAND_DISPLAY')
            or os.getenv('XDG_SESSION_TYPE') in ('x11', 'wayland')):
        raise RuntimeError('Run outside a display session')
    runtime = os.getenv('XDG_RUNTIME_DIR')
    if not runtime and sys.platform == 'linux':
        runtime = f'/run/user/{os.getuid()}'
    display = list(Path('/tmp/.X11-unix').glob('X*'))
    if runtime:
        display.extend(Path(runtime).glob('wayland-*'))
    for path in display:
        if path.is_socket() and os.access(path, os.W_OK):
            raise RuntimeError(f'Accessible display socket {path.name}')
    for pattern in ('dri/*', 'dxg', 'nvidia*', 'kfd', 'snd/*', 'dsp*', 'input/js[0-9]*', 'input/event*'):
        for path in Path('/dev').glob(pattern):
            if not path.is_char_device() or not (os.access(path, os.R_OK) or os.access(path, os.W_OK)):
                continue
            if path.name.startswith('event'):
                properties = subprocess.check_output(
                    ['udevadm', 'info', '--query=property', '--name', path], text=True, timeout=5)
                tags = set(re.findall(r'^ID_INPUT_(\w+)=1$', properties, re.M))
                if not tags & {'JOYSTICK', 'GAMEPAD'} and tags & {
                        'KEYBOARD', 'MOUSE', 'KEY', 'TOUCHPAD', 'TOUCHSCREEN', 'SWITCH'}:
                    continue
            raise RuntimeError(f'Accessible device or unknown input class {path}')


def select_driver(manifest):
    if not manifest or os.pathsep in manifest or not Path(manifest).is_absolute() or not Path(manifest).is_file():
        raise RuntimeError(DRIVER_HELP)
    settings = dict(VK_DRIVER_FILES=manifest, VK_ICD_FILENAMES=manifest)
    if any(os.environ.get(key, manifest) != manifest for key in settings):
        raise RuntimeError(DRIVER_HELP)
    os.environ.update(settings, WGPU_BACKEND='vulkan')


def lavapipe():
    # Select only the native package on multiarch images. Mesa versions
    # differ on whether the manifest includes an architecture suffix.
    arch = subprocess.check_output(['dpkg', '--print-architecture'], text=True).strip()
    package = 'mesa-vulkan-drivers:' + arch
    files = subprocess.run(['dpkg-query', '-L', package], text=True, capture_output=True)
    paths = [p for p in files.stdout.splitlines() if Path(p).match('lvp_icd*.json')]
    if files.returncode or len(paths) != 1:
        raise RuntimeError(DRIVER_HELP)
    select_driver(paths[0])
    versions = subprocess.check_output(['dpkg-query', '-W', package, 'libvulkan1:' + arch, 'udev'], text=True)
    return dict(manifest=paths[0], packages=versions.splitlines())


def check_adapter(g):
    if not (g['backend'] == 'Vulkan' and g['device_type'] == 'Cpu'
            and g['adapter'].startswith('llvmpipe (') and g['driver'] == 'llvmpipe'
            and g['driver_info'].startswith('Mesa ')):
        raise RuntimeError(f'Unexpected software Vulkan adapter {g}. {DRIVER_HELP}')


def observations(run, names):
    # --show-output keeps the libtest verdicts separate from test output.
    run.check_returncode()
    lines = run.stdout.splitlines()
    passed = sorted(line for line in lines if line.startswith('test ') and line.endswith(' ... ok'))
    assert passed == sorted(f'test {name} ... ok' for name in names), (passed, names)
    summary = f'test result: ok. {len(names)} passed; 0 failed; 0 ignored;'
    assert any(line.startswith(summary) for line in lines), 'missing test summary'
    output = {}
    for name in names:
        start = lines.index(f'---- {name} stdout ----') + 1
        end = lines.index('', start)
        assert end > start, f'no observations for {name}'
        output[name] = lines[start:end]
    return output


def ignored(target, *names):
    # The driver can write to stderr in the middle of a libtest verdict.
    run = subprocess.run(['timeout', '-k', '10s', '10m', 'cargo', 'test', '--locked', '--release', *target,
                          '--', '--ignored', '--exact', '--show-output', '--test-threads=1', *names],
                         capture_output=True, text=True)
    try:
        return observations(run, names)
    except Exception:
        print(run.stdout[-2000:], run.stderr[-1000:], file=sys.stderr)
        raise


def sphere(g):
    lines = ignored(['-p', 'material-inspector', '--test', 'roughness'], SPHERE)[SPHERE]
    identity = ('sphere-v1 adapter={} backend=Vulkan type=Cpu driver={} info={}'
                .format(*(json.dumps(g[k]) for k in ('adapter', 'driver', 'driver_info'))))
    assert identity in lines, (lines, DRIVER_HELP)
    pixels, = [line for line in lines if line.startswith('sphere-v1 roughness_changed_pixels=')]
    assert re.fullmatch(r'sphere-v1 roughness_changed_pixels=[1-9]\d* pixels=16384 repeat=exact unlit=exact finite=true',
                        pixels), pixels
    return pixels


def shaders(g):
    output = ignored(['-p', 'ax-core', '--bin', 'ax-console'], MAP, HOOK, GAME)
    reload, = [line for line in output[MAP] if line.startswith('before rejection / after rejection / fresh load: ')]
    recovered, = [json.loads(line) for line in output[HOOK] if line.startswith('{') and '"draws_checked"' in line]
    assert recovered['recovered'] and recovered['draws_checked'] == 14
    assert (recovered['adapter'], recovered['driver']) == (g['adapter'], g['driver_info'])
    frames = [json.loads(line) for line in output[GAME] if line.startswith('{') and '"size"' in line]
    assert [frame['size'] for frame in frames] == [[640, 180], [1280, 360], [640, 180]]
    return {MAP: reload, HOOK: recovered, GAME: [{k: f[k] for k in ('size', 'sha256')} for f in frames]}


def keep_failure(root, frames, dest, folder=None):
    # Only the first failed case and tick. Never upload the whole scratch directory.
    case = frames.get('case')
    if not case:
        return
    if folder is None:
        folder = root/'play'/case
    path = folder/'report.json'
    if not path.is_file() or path.stat().st_size > 65536:
        return
    doc = json.loads(path.read_bytes())
    tick = frames.get('tick', doc.get('failed_tick'))
    if tick is None:
        tick = frames.get('expected_tick')
    dest.mkdir()
    shutil.copyfile(path, dest/'report.json')
    if tick is None:
        return
    remaining = 2 << 20
    files = [root/f'expected-{tick}.rgba', root/f'{case}-delta-{tick}.rgba']
    files += [folder/a['path'] for a in doc['artifacts'] if Path(a['path']).name == a['path']
              and (a['role'] in ('audio', 'cues')
                   or a.get('tick') == tick and a['role'] in ('frame', 'scene', 'indices'))]
    for item in files:
        if item.is_file() and not item.is_symlink() and item.stat().st_size <= remaining:
            remaining -= item.stat().st_size
            shutil.copyfile(item, dest/item.name)


def pulse(root, kit, data, dest):
    """Require both saved expectations to fail through DevKit, then restore the original project."""
    root.mkdir()
    subprocess.run([kit, 'copy', 'pulse', 'duel'], cwd=root, timeout=30, check=True)
    frames, audio = root/'duel/frames.json', root/'duel/bank.toml'
    original, plan = frames.read_bytes(), audio.read_bytes()
    wrong = json.loads(original)
    wrong['frames'][1]['pixels'][0][2] = [0, 0, 0, 255]
    quiet = plan.replace(b'right = [0.02, 0.9]', b'right = [0.0, 0.01]')
    bank = data['offline']['bank']
    adapter = data['frames']['adapter']
    results = data['pulse'] = {}
    for reason in ('pixel_mismatch', 'audio_mismatch', None):
        frames.write_bytes(json.dumps(wrong).encode() if reason == 'pixel_mismatch' else original)
        audio.write_bytes(quiet if reason == 'audio_mismatch' else plan)
        # A completed mismatch rotates the previous result. Read only this invocation's stage.
        before = set(root.glob('ax-test-*'))
        run = subprocess.run([kit, 'test', 'duel', '--scenario', 'bank', '--capture'],
                             cwd=root, capture_output=True, timeout=150)
        fresh = set(root.glob('ax-test-*')) - before
        assert len(fresh) == 1, (reason, run.returncode, run.stderr[-512:])
        folder = fresh.pop()/'case-2'
        try:
            r = json.loads((folder/'report.json').read_bytes())
            diff = r['first_difference']
            assert run.returncode == r['exit'] == int(reason is not None) and not r['partial'], (reason, r['reason'])
            assert r['reason'] == reason and passed(run.stdout, b'bank') == (reason is None), (reason, diff)
            assert r['identity']['player_sha256'] == bank['player_sha256'] and r['trace_sha256'] == bank['trace_sha256']
            assert all(r['graphics'][k] == v for k, v in adapter.items())
            if reason is None:
                assert r['status'] == 'ok' and diff is None and r['max_depth'] == 12
                assert r['capture']['completed'] == 2 and r['audio']['frames'] == bank['frames']
                assert digest((folder/'mix.wav').read_bytes()) == bank['mix_sha256']
                results['recovered'] = dict(frames=r['capture']['completed'], trace_sha256=r['trace_sha256'])
                continue
            assert r['status'] == 'mismatch' and r['failed_tick'] == diff['tick'] == 1
            assert f'bank failed: tick 1: {reason}'.encode() in run.stdout
            results[reason] = diff
            if reason == 'pixel_mismatch':
                assert (diff['at'], diff['view'], diff['xy']) == ('confirmed:1', 'spectator', [58, 41])
                assert diff['expected'] == [0, 0, 0, 255] and diff['actual'] == [255]*4
            else:
                assert (diff['audio'], diff['channel'], diff['frame']) == ('peak', 'right', 403)
                assert diff['detail']['got'] > diff['detail']['wanted'][1]
        except Exception:
            keep_failure(root, dict(case='bank', expected_tick=1), dest, folder)
            raise


def check(directory):
    if not __debug__ or sys.platform != 'linux':
        raise RuntimeError('Use Linux with Python assertions enabled')
    data = {'status': 'failed', 'revision': os.getenv('GITHUB_SHA'), 'offline': None,
            'frames': {}, 'pulse': None, SPHERE: None, MAP: None, HOOK: None, GAME: None}
    case = 'offline sound'
    try:
        audio = json.loads((directory/'offline.json').read_bytes())
        assert set(audio) == {'bank', 'encore'}, audio
        assert audio['bank'].get('mix_sha256') and audio['encore'].get('starts'), 'missing offline mix or music'
        data['offline'] = audio
        case = 'headless Linux host'
        check_host()
        if not data['revision']:
            data['revision'] = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
        case = 'software Vulkan'
        data.update(lavapipe())
        case = 'Frames'
        with tempfile.TemporaryDirectory(prefix='ax-frames-') as temp:
            root = Path(temp)/'capture'
            console, kit = release_pair()
            try:
                capture(root, console, kit, linux=data['frames'])
            except Exception:
                keep_failure(root, data['frames'], directory/'failure')
                raise
            frames = data['frames']
            assert frames['console'] == audio['bank']['player_sha256'], 'the distribution and Frames used different Consoles'
            assert {'missing', 'incompatible', 'omit', 'pickup_late', 'images', 'png_sha256'} <= frames.keys()
            g = frames['adapter']
            check_adapter(g)
            case = 'Pulse bank'
            pulse(Path(temp)/'pulse', kit, data, directory/'failure')
        case = SPHERE
        data[SPHERE] = sphere(g)
        case = 'mapping and canvas shaders'
        data.update(shaders(g))
        data['status'] = 'passed'
        summary = (f"PASS. Pulse bank pixel and peak recovery, Cue encore, Pickup late, Frames, {SPHERE}, "
                   f"map cancellation and shaders. "
                   f"{g['backend']} {g['device_type']} {g['adapter']} {g['driver']} {g['driver_info']}.")
    except Exception as error:
        detail = f'{type(error).__name__} {error}'[:1024]
        if isinstance(error, subprocess.CalledProcessError) and error.stdout:
            detail += '\n' + error.stdout[-1200:]
        case = data['frames'].get('case', case)
        data['failure'] = dict(case=case, detail=detail)
        summary = f'FAIL. {case}. {detail.splitlines()[0]}. See the linux-headless artifact.'
        raise
    finally:
        (directory/'report.json').write_text(json.dumps(data, indent=2)+'\n')
        print(summary)
        if output := os.getenv('GITHUB_STEP_SUMMARY'):
            with Path(output).open('a') as f:
                print('### Headless Linux\n', summary, file=f)


if __name__ == '__main__':
    check(Path(sys.argv[1]))
