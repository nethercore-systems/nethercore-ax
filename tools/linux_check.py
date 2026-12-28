"""Require the shipped Linux Console, headless Lavapipe and the existing offline mix."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from direct_check import capture
from pickup_support import release_pair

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


def keep_failure(root, frames, dest):
    # Only the first failed case and tick. Never upload the whole scratch directory.
    case = frames.get('case')
    if not case:
        return
    folder = root/'play'/case
    path = folder/'report.json'
    if not path.is_file() or path.stat().st_size > 65536:
        return
    doc = json.loads(path.read_bytes())
    tick = frames.get('tick', doc.get('failed_tick'))
    dest.mkdir()
    shutil.copyfile(path, dest/'report.json')
    if tick is None:
        return
    remaining = 2 << 20
    files = [root/f'expected-{tick}.rgba', root/f'{case}-delta-{tick}.rgba']
    files += [folder/a['path'] for a in doc['artifacts'] if a.get('tick') == tick
              and a['role'] in ('frame', 'scene', 'indices') and Path(a['path']).name == a['path']]
    for item in files:
        if item.is_file() and not item.is_symlink() and item.stat().st_size <= remaining:
            remaining -= item.stat().st_size
            shutil.copyfile(item, dest/item.name)


def check(directory):
    if not __debug__ or sys.platform != 'linux':
        raise RuntimeError('Use Linux with Python assertions enabled')
    data = {'status': 'failed', 'revision': os.getenv('GITHUB_SHA'), 'offline': None,
            'frames': {}, SPHERE: None, MAP: None, HOOK: None, GAME: None}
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
            try:
                capture(root, *release_pair(), linux=data['frames'])
            except Exception:
                keep_failure(root, data['frames'], directory/'failure')
                raise
        frames = data['frames']
        assert frames['console'] == audio['bank']['player_sha256'], 'the distribution and Frames used different Consoles'
        assert {'missing', 'incompatible', 'omit', 'pickup_late', 'images', 'png_sha256'} <= frames.keys()
        g = frames['adapter']
        check_adapter(g)
        case = SPHERE
        data[SPHERE] = sphere(g)
        case = 'mapping and canvas shaders'
        data.update(shaders(g))
        data['status'] = 'passed'
        summary = (f"PASS. Pulse bank, Cue encore, Pickup late, Frames, {SPHERE}, map cancellation and shaders. "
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
