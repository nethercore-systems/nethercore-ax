"""Inert Dev promotion checks. No network, tokens, executable files or attestation service."""
from dataclasses import replace
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import dev
import kit_support as kit
from pickup_support import digest


BUILD = dev.Build('1' * 40, 71, 2, 83, 1)


class Promotion(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.object(dev, 'gh', self.fake))
        self.head = BUILD.sha
        self.check = dict(id=71, run_attempt=2, workflow_id=438907642, path='.github/workflows/check.yml',
                          event='push', head_branch='main', head_sha=self.head, status='completed', conclusion='success',
                          repository=dict(id=1481374669, full_name=dev.REPO, private=False),
                          head_repository=dict(id=1481374669))
        self.jobs = [dict(name=name, run_id=71, run_attempt=2, head_sha=self.head, status='completed', conclusion='success')
                     for name in ('check (ubuntu-24.04)', 'check (windows-2022)', 'compare-traces')]
        self.artifacts, self.downloads, self.uploads = [], {}, {}
        self.tags = []
        self.previous = dict(id=90, draft=False, assets=['retained'])
        self.releases: dict[int, dict] = {90: self.previous.copy()}
        self.make_host('windows-2022', '.exe')
        self.make_host('ubuntu-24.04', '')

    def tearDown(self):
        self.assertEqual(self.releases[90], self.previous)

    def add(self, name, files):
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            for filename, contents in files.items():
                archive.writestr(filename, contents)
        ident = len(self.artifacts) + 1
        raw = self.downloads[ident] = data.getvalue()
        self.artifacts.append(dict(id=ident, name=name, expired=False, size_in_bytes=len(raw),
                                   digest='sha256:' + digest(raw), workflow_run=dict(
                                       id=71, repository_id=1481374669, head_repository_id=1481374669,
                                       head_branch='main', head_sha=BUILD.sha)))

    def make_host(self, host, suffix, *, revision=BUILD.sha, standalone=b'console.exe', bad_report=False):
        output = Path(self.enterContext(tempfile.TemporaryDirectory()))
        apps = {'ax-console' + suffix: b'console' + suffix.encode(), 'ax-devkit' + suffix: b'tools'}
        _, names = kit.layout(apps)
        kit.write_archive(output / names[0], {'apps/' + k: v for k, v in apps.items()})
        if suffix:
            kit.write_archive(output / names[1], {'ax-console.exe': standalone})
        files = {name: kit.read(output / name) for name in names}
        files['receipt.json'] = kit.receipt(revision, apps, output)
        self.add(f'ax-dev-{host}-71-2', files)
        binary = '*' if suffix else ' '
        lines = [f'{digest(v)} {binary}target/release/{k}' for k, v in apps.items()]
        self.add(f'copy-floor-{host}-{BUILD.sha}', {'apps.sha256': '\r\n'.join(lines[::-1] if bad_report else lines)})

    def fake(self, command, path, *args, data=b''):
        if command == 'attestation':
            self.assertEqual(path, 'verify')
            self.assertEqual(args[1:], ('--bundle', str(self.bundle), '--repo', dev.REPO, '--source-ref',
                                        'refs/heads/main', '--source-digest', BUILD.sha, '--signer-workflow',
                                        f'{dev.REPO}/.github/workflows/dev.yml', '--deny-self-hosted-runners'))
            if kit.read(self.bundle) != digest(kit.read(Path(args[0]))).encode():
                raise ValueError('test bundle mismatch')
            return b''
        self.assertEqual(command, 'api')
        prefix = f'https://uploads.github.com/repos/{dev.REPO}/releases/'
        if path.startswith(prefix):
            ident, name = path[len(prefix):].split('/assets?name=')
            self.assertEqual(args[:-1], ('--method', 'POST', '-H', 'Content-Type: application/octet-stream', '--input'))
            data = kit.read(Path(args[-1]))
            row = self.releases[int(ident)]
            self.assertTrue(row['draft'])
            self.assertNotIn((ident, name), self.uploads)
            self.uploads[ident, name] = data
            asset = len(self.uploads)
            result = dict(id=asset, name=name, state='uploaded', size=len(data), digest='sha256:' + digest(data),
                          url=f'{dev.API}/releases/assets/{asset}', browser_download_url='provisional')
            row['assets'].append(result)
        else:
            path = path.removeprefix(f'repos/{dev.REPO}/')
            if path.startswith('actions/artifacts/'):
                return self.downloads[int(path.split('/')[2])]
            if path.startswith('actions/workflows/438907642/runs?'):
                result = dict(workflow_runs=[self.check])
            elif path == 'actions/runs/71/attempts/2/jobs?per_page=100':
                result = dict(jobs=self.jobs, total_count=len(self.jobs))
            elif path == 'actions/runs/71/artifacts?per_page=100':
                result = dict(artifacts=self.artifacts, total_count=len(self.artifacts))
            elif path == 'git/ref/heads/main':
                result = dict(object=dict(sha=self.head))
            elif path.startswith('git/matching-refs/tags/'):
                result = self.tags
            elif path == 'releases':
                self.assertEqual(args[1], 'POST')
                ident = 90 + len(self.releases)
                result = self.releases[ident] = dict(id=ident, assets=[], **json.loads(data))
            else:
                self.assertTrue(path.startswith('releases/'))
                result = self.releases[int(path.split('/')[1])]
                if args[1] == 'PATCH':
                    self.assertTrue(result['draft'])
                    self.assertEqual(len(result['assets']), 5)
                    result.update(json.loads(data))
                else:
                    self.assertEqual(args[1], 'GET')
        return json.dumps(result).encode()

    def stage(self, build=BUILD):
        root = self.root / build.tag
        root.mkdir()
        self.assertTrue(build.stage(root))
        self.bundle = root / 'test-bundle'
        self.bundle.write_bytes(digest(kit.read(root / 'dev.json')).encode())
        return root

    def test_entry_requires_trusted_workflow(self):
        output = self.root / 'out'
        env = dict(GITHUB_EVENT_NAME='workflow_run', GITHUB_WORKFLOW_REF=f'{dev.REPO}/{dev.WORKFLOW}@refs/heads/main',
                   GITHUB_SHA=BUILD.sha, GITHUB_WORKFLOW_SHA='2' * 40, CHECK_RUN='71', CHECK_ATTEMPT='2',
                   GITHUB_RUN_ID='83', GITHUB_RUN_ATTEMPT='1', RUNNER_TEMP=str(self.root), GITHUB_OUTPUT=str(output))
        with patch.object(dev.os, 'environ', env), patch.object(dev.sys, 'argv', ['dev.py', 'stage']):
            with self.assertRaisesRegex(ValueError, 'trusted AX publisher'):
                dev.main()
            self.assertFalse(output.exists())
            env['GITHUB_WORKFLOW_SHA'] = BUILD.sha
            dev.main()
        self.assertEqual(output.read_text(), 'ready=true\n')
        self.assertTrue((self.root / 'ax-dev' / 'dev.json').is_file())

    def test_interrupt_then_recover(self):
        root = self.stage()
        self.bundle.write_bytes(b'wrong')
        with self.assertRaisesRegex(ValueError, 'bundle mismatch'):
            BUILD.publish(root, self.bundle)
        retry = replace(BUILD, promotion=2)
        root = self.stage(retry)
        self.assertTrue(retry.publish(root, self.bundle))
        self.assertTrue(self.releases[91]['draft'])
        released = self.releases[92]
        self.assertFalse(released['draft'])
        self.assertTrue(released['prerelease'])
        self.assertEqual(released['make_latest'], 'false')
        self.assertEqual(released['target_commitish'], BUILD.sha)
        self.assertNotEqual(self.releases[91]['tag_name'], released['tag_name'])
        body = released['body']
        self.assertIn('Windows and Linux cannot play together', body)
        self.assertIn('same Console executable', body)
        self.assertIn('exact Dev tag', body)
        self.assertIn('ax-console-windows-x86_64.zip', body)
        self.assertIn('Linux Console', body)
        self.assertIn(f'({dev.WEB}/blob/{BUILD.sha}/README.md#dev-downloads)', body)
        manifest = json.loads(self.uploads['92', 'dev.json'])
        self.assertEqual(manifest['revision'], BUILD.sha)
        self.assertEqual(manifest['check']['attempt'], 2)
        self.assertEqual(manifest['publisher']['attempt'], 2)
        self.assertEqual(manifest['release']['id'], 92)
        self.assertEqual(self.uploads['92', 'dev.jsonl'], kit.read(self.bundle))
        for host in manifest['hosts'].values():
            self.assertEqual(len(host['applications']), 2)
            for name, asset in host['archives'].items():
                data = self.uploads['92', name]
                self.assertEqual(data, kit.read(root / host['target'] / name))
                self.assertEqual(asset['sha256'], digest(data))
                self.assertEqual(asset['url'], f'{dev.WEB}/releases/download/{retry.tag}/{name}')
                self.assertEqual(asset['api'], f"{dev.API}/releases/assets/{asset['id']}")

    def test_ineligible(self):
        self.assertFalse(replace(BUILD, run=70).stage(self.root))
        self.assertFalse(replace(BUILD, attempt=1).stage(self.root))
        for row, changes in [(self.check, dict(event='workflow_dispatch')), (self.check, dict(path='other.yml')),
                             (self.check['repository'], dict(id=1)), (self.check['repository'], dict(private=True)),
                             (self.jobs[2], dict(conclusion='failure')), (self.jobs[0], dict(run_attempt=1)),
                             (self.jobs[1], dict(name='other')), (self.artifacts[0], dict(expired=True)),
                             (self.artifacts[0]['workflow_run'], dict(id=70)),
                             (self.artifacts[0], dict(name=self.artifacts[1]['name']))]:
            with self.subTest(changes=changes), patch.dict(row, changes), self.assertRaises(ValueError):
                BUILD.stage(self.root)
        self.tags.append(BUILD.tag)
        with self.assertRaisesRegex(ValueError, 'tag'):
            BUILD.stage(self.root)
        self.assertEqual(len(self.releases), 1)

    def test_missing_or_changed_artifact(self):
        missing = self.artifacts.pop(0)
        with self.assertRaisesRegex(ValueError, 'missing Dev artifact'):
            BUILD.stage(self.root)
        self.artifacts.insert(0, missing)
        self.downloads[1] += b'damaged'
        with self.assertRaisesRegex(ValueError, 'size or digest'):
            BUILD.stage(self.root)
        self.assertEqual(len(self.releases), 1)

    def test_valid_wrappers_wrong_contents(self):
        for case, error in [(dict(revision='2' * 40), 'handoff'), (dict(standalone=b'other'), 'standalone'),
                            (dict(bad_report=True), 'native release')]:
            with self.subTest(case=case), tempfile.TemporaryDirectory() as root:
                self.artifacts.clear()
                self.make_host('windows-2022', '.exe', **case)
                with self.assertRaisesRegex(ValueError, error):
                    BUILD.stage(Path(root))
        self.assertEqual(len(self.releases), 1)

    def test_changed_draft(self):
        root = self.stage()
        for changes in (dict(id=99), dict(size=99), dict(state='new'), dict(digest='wrong'), dict(url='other')):
            with self.subTest(changes=changes), patch.dict(self.releases[91]['assets'][0], changes):
                with self.assertRaises(ValueError):
                    BUILD.publish(root, self.bundle)
        self.assertTrue(self.releases[91]['draft'])

    def test_late_completion(self):
        root = self.stage()
        self.head = '3' * 40
        self.assertFalse(BUILD.publish(root, self.bundle))
        self.assertTrue(self.releases[91]['draft'])
        self.assertFalse(BUILD.stage(self.root))
        self.assertEqual(len(self.releases), 2)
