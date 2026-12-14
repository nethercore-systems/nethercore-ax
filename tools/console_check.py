"""Exercise the shipped Console from a moved directory, without a terminal."""
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile

from mesh_check import SESSION, digest, pickup_trace, write_pickup_inputs


WINDOWS = os.name == 'nt'
SUFFIX = '.exe' if WINDOWS else ''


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


def check_devkit(bin_dir, root, env):
    kit = root / ('ax-devkit' + SUFFIX)
    console = root / ('ax-console' + SUFFIX)
    shutil.copy2(bin_dir / kit.name, kit)
    # A real Console on PATH and in the project must not rescue a missing sibling.
    project = root / 'source'
    isolated = dict(env, PATH=str(project))

    def run(args, code=0):
        p = sp.run([kit, *args.split()], cwd=root, env=isolated, timeout=45,
                   stdin=sp.DEVNULL, capture_output=True, start_new_session=not WINDOWS,
                   creationflags=sp.CREATE_NO_WINDOW if WINDOWS else 0)
        assert p.returncode == code and bool(p.stderr) == bool(code), p
        print('DevKit', args, code, p.stderr.decode().strip())
        return p

    assert b'export PROJECT_DIR' in run('').stdout
    run('copy queries source')
    shutil.copy2(bin_dir / console.name, project / console.name)
    run('export source standalone.axrom')
    rom = root / 'standalone.axrom'
    assert json.loads(run('inspect rom standalone.axrom').stdout)['packaged'] == rom.stat().st_size
    assert b'matching ax-console' in run('check source missing', 1).stderr
    assert not (root / 'missing/receipt').exists()
    # CI builds both profiles. A real but stale sibling must fail before
    # admission, even with valid inputs and a matching Console on PATH.
    other = bin_dir.parent / 'debug' / console.name
    assert digest(other.read_bytes()) != digest((bin_dir / console.name).read_bytes())
    shutil.copy2(other, console)
    for command in ('try queries', 'check source', 'play source'):
        name = 'mixed-' + command.split()[0]
        failure = run(f'{command} {name}', 1)
        assert b'matching ax-console' in failure.stderr and b'Receipt:' not in failure.stdout
        assert (root / name / 'game.axrom').read_bytes() == rom.read_bytes()
        assert not (root / name / 'receipt').exists()
    shutil.copy2(bin_dir / console.name, console)
    run('try queries mixed-try', 1)
    assert not (root / 'mixed-try/receipt').exists()
    run('try queries matched')
    retry = json.loads((root / 'matched/receipt/report.json').read_bytes())
    assert retry['forward'] == 14 and retry['identity']['player_sha256'] == digest(console.read_bytes())
    session = project / 'session.json'
    original = session.read_bytes()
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


def check(bin_dir, root):
    play = root / 'moved game'
    play.mkdir()
    exe = play / ('ax-console' + SUFFIX)
    shutil.copy2(bin_dir / exe.name, exe)
    exporter = bin_dir / ('ax-devkit' + SUFFIX)
    cart = root / 'game.axrom'
    sp.run([exporter, 'export', 'examples/pickup', cart], check=True, timeout=45, stdout=sp.PIPE)
    cart = cart.rename(play / cart.name)
    write_pickup_inputs(play)
    binary, rom = digest(exe.read_bytes()), digest(cart.read_bytes())
    print('Console', binary, 'ROM', rom, 'exporter', digest(exporter.read_bytes()))
    env = os.environ.copy()
    for key in ('DISPLAY', 'WAYLAND_DISPLAY'):
        env.pop(key, None)
    check_devkit(bin_dir, root, env)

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

    assert b'explicit command and session' in invoke([exe, 'game.axrom'], 2)
    worker = [exe, '--ax-compile-worker']
    assert b'usage' in invoke(worker, 2)
    for source, code in [(b'return {}', 0), (b'return )', 73)]:
        p = sp.run(worker, cwd=play, env=dict(env, AX_COMPILER_CHILD='1'),
                   input=source, capture_output=True, timeout=15)
        assert p.returncode == code and not p.stdout, p.returncode
        if code:
            assert not p.stderr
        else:
            frame = p.stderr[:-32]
            assert digest(frame) == p.stderr[-32:].hex()
            assert 0 < int.from_bytes(frame[:4], 'little') < len(frame) - 4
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
    if WINDOWS and sys.argv[1] == '--attachment':
        check_attachment(Path(sys.argv[2]))
        sys.exit(0)
    with tempfile.TemporaryDirectory(prefix='AX Console ') as directory:
        check(Path(sys.argv[1]).resolve(), Path(directory))
