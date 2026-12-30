"""Promote a single complete Check attempt. Never run downloaded files."""
from dataclasses import dataclass
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tarfile
import zipfile

import kit_support as kit
from pickup_support import digest


REPO = 'nethercore-systems/nethercore-ax'
REPO_ID = 1481374669
WEB = f'https://github.com/{REPO}'
API = f'https://api.github.com/repos/{REPO}'
CHECK = '.github/workflows/check.yml'
WORKFLOW = '.github/workflows/dev.yml'
HOSTS = {'windows-2022': '.exe', 'ubuntu-24.04': ''}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def number(value):
    require(type(value) is int and value > 0, 'expected a positive ID or attempt')
    return value


def gh(*args, data=None):
    result = subprocess.run(['gh', *args], input=data, capture_output=True)
    require(result.returncode == 0, 'GitHub request or provenance verification failed')
    return result.stdout


def api(path, method='GET', **fields):
    data = json.dumps(fields).encode() if fields else None
    return json.loads(gh('api', f'repos/{REPO}/{path}', '--method', method,
                         *(['--input', '-'] if data else []), data=data))


def unique(records, key):
    rows = {row['name']: row for row in records[key]}
    require(len(rows) == len(records[key]) == records['total_count'], 'duplicate or truncated GitHub results')
    return rows


def artifact(record):
    ident = number(record['id'])
    require(record['expired'] is False, 'expired Check artifact')
    raw = gh('api', f'repos/{REPO}/actions/artifacts/{ident}/zip')
    require(len(raw) == record['size_in_bytes'] and 'sha256:' + digest(raw) == record['digest'],
            'Check artifact size or digest differs')
    return zipfile.ZipFile(io.BytesIO(raw))


def applications(path, members):
    # Read only the application bytes, in the same order as the producer.
    if path.suffix == '.zip':
        with zipfile.ZipFile(path) as source:
            entries = [item for item in source.infolist() if item.filename in members]
            require(sorted(item.orig_filename for item in entries) == sorted(members)
                    and all(stat.S_ISREG(item.external_attr >> 16) for item in entries),
                    'wrong Windows applications')
            return [source.read(name) for name in members]
    with tarfile.open(path, 'r:gz') as source:
        files = {}
        for item in source:
            if item.name in members:
                require(item.name not in files and item.type == tarfile.REGTYPE and item.mode == 0o755,
                        'wrong Linux applications')
                stream = source.extractfile(item)
                if stream is None:
                    raise ValueError('missing Linux application data')
                with stream:
                    files[item.name] = stream.read()
        require(len(files) == len(members), 'missing Linux applications')
        return [files[name] for name in members]


def checked_host(root, sha, suffix, handoff, report):
    names = ['ax-console' + suffix, 'ax-devkit' + suffix]
    target, archives = kit.layout(names)
    output = root / target
    output.mkdir()
    expected = ['receipt.json', *archives]
    with artifact(handoff) as source:
        require(sorted(item.orig_filename for item in source.infolist()) == sorted(expected),
                'unexpected Dev artifact members')
        for name in expected:
            (output / name).write_bytes(source.read(name))
    apps = dict(zip(names, applications(output / archives[0], ['apps/' + n for n in names]), strict=True))
    kit.verify(output, sha, apps)
    if suffix:
        require(applications(output / archives[1], names[:1]) == [apps[names[0]]],
                'standalone Console differs from the paired Console')
    with artifact(report) as source:
        require(source.namelist().count('apps.sha256') == 1, 'missing or duplicate application hashes')
        lines = source.read('apps.sha256').decode('ascii').splitlines()
        require([line.replace(' *target/', '  target/') for line in lines]
                == [f'{digest(data)}  target/release/{name}' for name, data in apps.items()],
                'applications differ from the native release')
    return json.loads(kit.read(output / 'receipt.json'))


def remote_asset(row, name, identity, tag):
    ident = number(row['id'])
    require(row['name'] == name and row['state'] == 'uploaded'
            and row['url'] == f'{API}/releases/assets/{ident}' and row['size'] == identity['size']
            and row['digest'] == 'sha256:' + identity['sha256'], 'release asset differs')
    # GitHub can use provisional browser URLs until a draft is made public.
    return dict(**identity, id=ident, api=row['url'], url=f'{WEB}/releases/download/{tag}/{name}')


def upload(release, name, path, tag, expected=None):
    data = kit.read(path)
    identity = dict(size=len(data), sha256=digest(data))
    require(expected is None or expected == identity, 'staged archive changed')
    url = f'https://uploads.github.com/repos/{REPO}/releases/{release}/assets?name={name}'
    row = json.loads(gh('api', url, '--method', 'POST', '-H', 'Content-Type: application/octet-stream',
                        '--input', str(path)))
    return remote_asset(row, name, identity, tag)


@dataclass(frozen=True)
class Build:
    sha: str
    run: int
    attempt: int
    publisher: int
    promotion: int

    @property
    def tag(self):
        return f'dev-{self.sha}-{self.publisher}-{self.promotion}'

    def current(self):
        runs = api(f'actions/workflows/438907642/runs?branch=main&event=push&head_sha={self.sha}&per_page=1')
        require(len(runs['workflow_runs']) == 1, 'missing main Check run')
        run = runs['workflow_runs'][0]
        if run['id'] != self.run or run['run_attempt'] != self.attempt:
            return False
        require(run['workflow_id'] == 438907642 and run['path'] == CHECK and run['head_sha'] == self.sha
                and run['event'] == 'push' and run['head_branch'] == 'main'
                and run['status'] == 'completed' and run['conclusion'] == 'success'
                and run['repository']['id'] == run['head_repository']['id'] == REPO_ID
                and run['repository']['full_name'] == REPO and run['repository']['private'] is False,
                'not a successful public AX main Check')
        jobs = unique(api(f'actions/runs/{self.run}/attempts/{self.attempt}/jobs?per_page=100'), 'jobs')
        require(set(jobs) == {'compare-traces', *(f'check ({name})' for name in HOSTS)}
                and all(job['run_id'] == self.run and job['run_attempt'] == self.attempt
                        and job['head_sha'] == self.sha and job['status'] == 'completed'
                        and job['conclusion'] == 'success' for job in jobs.values()),
                'incomplete Check attempt')
        require(not api(f'git/matching-refs/tags/{self.tag}'), 'Dev tag already exists')
        return api('git/ref/heads/main')['object']['sha'] == self.sha

    def draft(self, release, assets):
        row = api(f'releases/{release}')
        require(row['id'] == release and row['tag_name'] == self.tag and row['target_commitish'] == self.sha
                and row['draft'] is True and row['prerelease'] is True, 'wrong release draft')
        require(len(row['assets']) == len(assets) == len({a['id'] for a in assets.values()})
                and {a['name'] for a in row['assets']} == set(assets), 'wrong draft asset set')
        for item in row['assets']:
            name = item['name']
            expected = assets[name]
            identity = dict(size=expected['size'], sha256=expected['sha256'])
            require(remote_asset(item, name, identity, self.tag) == expected, 'asset identity changed')

    def manifest(self, release, hosts):
        def source(workflow, run, attempt):
            return dict(workflow=f'{REPO}/{workflow}', run=run, attempt=attempt,
                        url=f'{WEB}/actions/runs/{run}/attempts/{attempt}')

        return dict(build=self.tag, revision=self.sha, check=source(CHECK, self.run, self.attempt),
                    publisher=source(WORKFLOW, self.publisher, self.promotion),
                    release=dict(id=release, url=f'{WEB}/releases/tag/{self.tag}'), hosts=hosts)

    def stage(self, root):
        if not self.current():
            return False
        records = unique(api(f'actions/runs/{self.run}/artifacts?per_page=100'), 'artifacts')
        hosts = {}
        ids = set()
        for host, suffix in HOSTS.items():
            names = (f'ax-dev-{host}-{self.run}-{self.attempt}', f'copy-floor-{host}-{self.sha}')
            require(all(name in records for name in names), 'missing Dev artifact or native report')
            files = [records[name] for name in names]
            for file in files:
                run = file['workflow_run']
                require(file['id'] not in ids and run['id'] == self.run and run['head_sha'] == self.sha
                        and run['repository_id'] == run['head_repository_id'] == REPO_ID
                        and run['head_branch'] == 'main', 'wrong Check artifact source')
                ids.add(file['id'])
            hosts[host] = checked_host(root, self.sha, suffix, *files)
        if not self.current():
            return False
        result = api('releases', 'POST', tag_name=self.tag, target_commitish=self.sha,
                     name=f'Dev {self.sha[:12]} · Check {self.run}.{self.attempt}', draft=True, prerelease=True,
                     body=f'AX Dev at {self.sha}. [Choose and verify a download]'
                          f'({WEB}/blob/{self.sha}/README.md#dev-downloads).\n\n'
                          '**Windows and Linux cannot play together in this Dev release.** '
                          'Everyone needs the same Console executable from the host’s exact Dev tag. '
                          'On Windows, `ax-console-windows-x86_64.zip` is enough. The Windows kit includes '
                          'the same `ax-console.exe`. For scripted Linux sessions, use that tag’s Linux '
                          'Console on every computer.')
        release = number(result['id'])
        self.draft(release, {})
        assets = {}
        for receipt in hosts.values():
            for name, identity in receipt['archives'].items():
                asset = upload(release, name, root / receipt['target'] / name, self.tag, identity)
                assets[name] = receipt['archives'][name] = asset
        self.draft(release, assets)
        (root / 'dev.json').write_text(json.dumps(self.manifest(release, hosts), indent=2) + '\n', encoding='utf-8')
        return True

    def publish(self, root, bundle):
        manifest = root / 'dev.json'
        gh('attestation', 'verify', str(manifest), '--bundle', str(bundle), '--repo', REPO,
           '--source-ref', 'refs/heads/main', '--source-digest', self.sha, '--signer-workflow',
           f'{REPO}/{WORKFLOW}', '--deny-self-hosted-runners')
        record = json.loads(kit.read(manifest))
        release = number(record['release']['id'])
        hosts = record['hosts']
        require(record == self.manifest(release, hosts) and set(hosts) == set(HOSTS), 'wrong Dev manifest')
        assets = {name: value for host in hosts.values() for name, value in host['archives'].items()}
        self.draft(release, assets)
        for name, path in [('dev.json', manifest), ('dev.jsonl', bundle)]:
            assets[name] = upload(release, name, path, self.tag)
        self.draft(release, assets)
        if not self.current():
            return False
        api(f'releases/{release}', 'PATCH', draft=False, prerelease=True, make_latest='false')
        return True


def main():
    env = os.environ
    require(env['GITHUB_EVENT_NAME'] == 'workflow_run'
            and env['GITHUB_WORKFLOW_REF'] == f'{REPO}/{WORKFLOW}@refs/heads/main'
            and env['GITHUB_WORKFLOW_SHA'] == env['GITHUB_SHA'] and re.fullmatch('[0-9a-f]{40}', env['GITHUB_SHA']),
            'expected the trusted AX publisher on main')
    build = Build(env['GITHUB_SHA'], *(number(int(env[key])) for key in
                  ('CHECK_RUN', 'CHECK_ATTEMPT', 'GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT')))
    root = Path(env['RUNNER_TEMP']) / 'ax-dev'
    if sys.argv[1:] == ['stage']:
        root.mkdir()
        if build.stage(root):
            with open(env['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
                print('ready=true', file=output)
            return
    elif sys.argv[1:] == ['publish']:
        if build.publish(root, Path(env['BUNDLE'])):
            return
    else:
        raise ValueError('expected stage or publish')
    print('Superseded Check. Leaving the previous publication available.')


if __name__ == '__main__':
    main()
