"""Build and check the native AX Dev archives before running anything from them."""
import gzip
import io
import json
from pathlib import Path
import re
import stat
import tarfile
import tomllib
import zipfile

from pickup_support import digest


ROOT = Path(__file__).resolve().parents[1]
NOTICES = 'assetc-ibl cpal dev-builds lazy_static libopus libxmp-lite luau luau-src ogg opus-rs regex-lite rubato symphonia wav_io zstd'
GUIDES = ('console first-duel luau-reference luau-profiles canvas-shaders screen-shaders surface-shaders '
          'collision-queries texture-generation')
TEXTURES = ('blend brick checker concrete deck devgrid grid noise paint pattern plate relief rgba rgba8 rows '
            'sample solid speckle tiles white')
FRAMES = 'ax.toml frames.json main.luau mesh.json session.json tests.json'


def read(path):
    if path.is_symlink() or not path.is_file() or not path.stat().st_size:
        raise ValueError(f'missing or invalid kit file: {path.name}')
    return path.read_bytes()


def notices():
    paths = ['LICENSE-MIT', 'LICENSE-APACHE', *(f'docs/{name}-LICENSE.txt' for name in NOTICES.split())]
    files = {name: read(ROOT / name) for name in paths}
    # ADR 0004 requires a source notice in addition to the MPL text.
    packages = tomllib.loads(read(ROOT / 'Cargo.lock').decode())['package']
    sources = {p['name']: p for p in packages if p['name'].startswith('symphonia')}
    if set(sources) != {'symphonia' + s for s in ('', '-core', '-common', '-metadata', '-bundle-flac',
                                                  '-bundle-mp3', '-codec-vorbis')}:
        raise ValueError('check Symphonia source list against ADR 0004')
    lines = ['Symphonia, copyright 2019–2026 The Project Symphonia Developers.',
             'Unmodified source archives and their SHA-256 checksums', '']
    for name, package in sorted(sources.items()):
        lines.append(f"{package['checksum']}  https://crates.io/api/v1/crates/{name}/{package['version']}/download")
    files['docs/symphonia-SOURCES.txt'] = ('\n'.join(lines) + '\n').encode()
    return files


def guides():
    paths = ['START.md', 'docs/ax-game.d.luau', 'docs/luau-filter.json',
             *(f'docs/{name}.md' for name in GUIDES.split()),
             *(f'authoring/textures/{name}.luau' for name in TEXTURES.split()),
             *(f'authoring/textures/{name}.toml' for name in ('brick', 'concrete', 'devgrid')),
             *(f'examples/frames/{name}' for name in FRAMES.split())]
    return {name: read(ROOT / name) for name in paths}


def mode(name):
    return 0o755 if name.startswith('apps/') or name == 'ax-console.exe' else 0o644


def write_archive(path, files):
    # No source paths, host ownership or local file attributes in the archive.
    if path.suffix == '.zip':
        with zipfile.ZipFile(path, 'x') as archive:
            for name, data in files.items():
                entry = zipfile.ZipInfo(name)
                entry.create_system = 3
                entry.external_attr = (stat.S_IFREG | mode(name)) << 16
                archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)
    else:
        with tarfile.open(path, 'x:gz', compresslevel=6) as archive:
            for name, data in files.items():
                item = tarfile.TarInfo(name)
                item.size = len(data)
                item.mode = mode(name)
                archive.addfile(item, io.BytesIO(data))


def extract(path, files, destination):
    """Only write the exact expected files, once each, into an empty installation."""
    destination.mkdir()
    remaining = set(files)

    def save(name, permissions, size, source):
        if name not in remaining or permissions != mode(name) or size != len(files[name]):
            raise ValueError(f'wrong archive member: {name}')
        data = source.read()
        if data != files[name]:
            raise ValueError(f'wrong archive member: {name}')
        remaining.remove(name)
        output = destination / name
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open('xb') as stream:
            stream.write(data)
        if path.suffix != '.zip':
            output.chmod(permissions)

    if path.suffix == '.zip':
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                attrs = entry.external_attr >> 16
                if not stat.S_ISREG(attrs):
                    raise ValueError(f'not a regular file: {entry.filename}')
                with archive.open(entry) as source:
                    save(entry.filename, stat.S_IMODE(attrs), entry.file_size, source)
    else:
        with gzip.open(path) as raw, tarfile.open(fileobj=raw, mode='r|') as archive:
            for item in archive:
                if item.type != tarfile.REGTYPE:
                    raise ValueError(f'not a regular file: {item.name}')
                source = archive.extractfile(item)
                if source is None:
                    raise ValueError(f'missing file data: {item.name}')
                with source:
                    save(item.name, item.mode, item.size, source)
            # tar can stop at the end marker without checking the gzip trailer.
            raw.read()
    if remaining:
        raise ValueError(f'missing archive members: {sorted(remaining)}')


def layout(apps):
    if set(apps) == {'ax-console.exe', 'ax-devkit.exe'}:
        return 'windows-x86_64', ['ax-dev-windows-x86_64.zip', 'ax-console-windows-x86_64.zip']
    if set(apps) == {'ax-console', 'ax-devkit'}:
        return 'linux-x86_64', ['ax-dev-linux-x86_64.tar.gz']
    raise ValueError('expected the native Console and DevKit')


def receipt(revision, apps, output):
    if not re.fullmatch('[0-9a-f]{40}', revision):
        raise ValueError('expected full Git revision')
    target, names = layout(apps)

    def identity(data):
        return dict(size=len(data), sha256=digest(data))

    fields = dict(revision=revision, target=target,
                  applications={name: identity(data) for name, data in apps.items()},
                  archives={name: identity(read(output / name)) for name in names})
    return (json.dumps(fields, indent=2) + '\n').encode()


def stage(root, revision, apps):
    output = root / 'dev'
    output.mkdir()
    common = notices()

    def install(name, directory, files):
        checks = [f'# AX {revision}', *(f'{digest(data)}  {key}' for key, data in sorted(files.items()))]
        files['SHA256SUMS'] = ('\n'.join(checks) + '\n').encode()
        write_archive(output / name, files)
        extract(output / name, files, root / directory)

    _, names = layout(apps)
    install(names[0], 'kit', {**common, **guides(), **{f'apps/{name}': data for name, data in apps.items()}})
    if len(names) == 2:
        install(names[1], 'moved game', {**common, 'ax-console.exe': apps['ax-console.exe']})
    (output / 'receipt.json').write_bytes(receipt(revision, apps, output))


def verify(output, revision, apps):
    _, names = layout(apps)
    if (output.is_symlink() or {p.name for p in output.iterdir()} != {'receipt.json', *names}
            or read(output / 'receipt.json') != receipt(revision, apps, output)):
        raise ValueError('Dev handoff differs from the checked archives or release binaries')
