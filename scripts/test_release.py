"""Release transactions against an in-memory GitHub API; never contacts GitHub."""
import base64, copy, hashlib, io, json, os, pathlib, re, shutil, subprocess, sys, tarfile, tempfile, unittest, urllib.error, urllib.parse, zipfile
from unittest import mock
import release as r
import release_ci as ci
import release_evidence as ev
import release_artifacts as artifacts


class ReleaseArtifactTests(unittest.TestCase):
    def test_round_trip_preserves_unicode_spaces_and_binary_hashes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            source, output = root / 'source tree', root / 'restored tree'
            paths = ['dist/setup/安裝輕羽注音.exe', 'dist/ui/語系 file.dll',
                     'dist/data/models/builtin/model', 'native/x64/featherkey_windows.lib',
                     'build/parallel/build-x64.json']
            expected = {}
            for index, name in enumerate(paths):
                file = source / name
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(bytes(range(256)) * (index + 1))
                expected[name] = r.filehash(file)
            archive = root / 'release inputs.tar'
            artifacts.main(['pack', str(archive), '--root', str(source), '--paths',
                            'dist', 'native', 'build/parallel/build-x64.json'])
            artifacts.main(['unpack', str(archive), '--root', str(output)])
            actual = {file.relative_to(output).as_posix(): r.filehash(file)
                      for file in output.rglob('*') if file.is_file()}
            self.assertEqual(actual, expected)

    def test_missing_build_input_fails_the_archive(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            with self.assertRaises(FileNotFoundError):
                artifacts.main(['pack', str(root / 'inputs.tar'), '--root', str(root),
                                '--paths', 'missing.dll'])

    def test_invalid_archive_cannot_be_extracted(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            archive = root / 'inputs.tar'
            archive.write_bytes(b'not a release archive')
            with self.assertRaises(tarfile.ReadError):
                artifacts.main(['unpack', str(archive), '--root', str(root / 'output')])

    def test_archive_cannot_write_outside_the_artifact_root(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            archive = root / 'inputs.tar'
            with tarfile.open(archive, 'w') as bundle:
                entry = tarfile.TarInfo('../outside.txt')
                entry.size = 7
                bundle.addfile(entry, io.BytesIO(b'outside'))
            with self.assertRaises(tarfile.OutsideDestinationError):
                artifacts.main(['unpack', str(archive), '--root', str(root / 'output')])
            self.assertFalse((root / 'outside.txt').exists())

class FakeGitHub:
    def __init__(self):
        self.repository = 'tavricccc/featherkey'
        self.repository_id = 1418506561
        self.release = None
        self.extra = []
        self.assets = []
        self.ref = None
        self.files = {}
        self.commit_pulls = {}
        self.run_jobs = {}
        self.run_artifacts = {}
        self.artifact_zips = {}
        self.git_commits = {}
        self.fail_get = None
        self.fail_download = None
        self.writes = []
        self.uploads = []
        self.fail_upload = None
        self.fail_publish = False
        self.release_runs = []
    def set_commit_files(self, sha, version, prerelease=None, recommended_stable='0.16.0',
                         build_linux=False, extra_cargo='', extra_channel=None, channel_override=None):
        if prerelease is None:
            prerelease = '-beta.' in version
        channel_data = {
            'version': version,
            'prerelease': prerelease,
            'recommended_stable': recommended_stable,
            'build_linux': build_linux,
        }
        if extra_channel:
            channel_data.update(extra_channel)
        if channel_override is not None:
            channel_data = copy.deepcopy(channel_override)
        channel = json.dumps(channel_data, indent=2) + '\n'
        cargo = (f'[package]\nname = "shanjie-windows"\nversion = "{version}"\nedition = "2021"\n\n'
                 f'[features]\ninput-diagnostics = []\n{extra_cargo}')
        lock = f'version = 4\n\n[[package]]\nname = "shanjie-windows"\nversion = "{version}"\n'
        csproj = f'<Project Sdk="Microsoft.NET.Sdk">\n  <PropertyGroup>\n    <Version>{version}</Version>\n  </PropertyGroup>\n</Project>\n'
        self.files[sha] = {
            'RELEASE-CHANNEL.json': channel,
            'windows/Cargo.toml': cargo,
            'windows/Cargo.lock': lock,
            'ui/Shanjie.UI.csproj': csproj,
        }
    def set_merged_pr(self, sha, head_sha, pr_number=138, base_ref='main', base_sha='c' * 40,
                      head_ref='feat/sync-upstream-reading-refills', head_repository='HolyBearTW/featherkey',
                      merged_at='2026-11-27T15:37:17Z'):
        head_files = self.files.setdefault(sha, {})
        for rel_path in ev.VERSION_FILES:
            if rel_path in self.files.get(base_sha, {}):
                head_files.setdefault(rel_path, self.files[base_sha][rel_path])
        self.commit_pulls[sha] = [{
            'number': pr_number,
            'state': 'closed',
            'merged_at': merged_at,
            'merge_commit_sha': sha,
            'base': {'ref': base_ref, 'sha': base_sha},
            'head': {'ref': head_ref, 'sha': head_sha, 'repo': {'full_name': head_repository}},
        }]
    def download_artifact(self, artifact_id, max_bytes=1024 * 1024):
        if self.fail_download and self.fail_download(artifact_id):
            raise self.fail_download(artifact_id)
        return self.artifact_zips.get(artifact_id)
    def request(self, method, path, body=None):
        if method == 'GET':
            if self.fail_get and self.fail_get(path):
                raise self.fail_get(path)
            if path.startswith('/git/trees/'):
                commit = path.split('/git/trees/', 1)[1].split('?', 1)[0]
                files = self.files.get(commit)
                if files is None:
                    return None
                return {'truncated': False, 'tree': [
                    {'path': p, 'mode': '100644', 'type': 'blob',
                     'sha': hashlib.sha1(data.encode() if isinstance(data, str) else data).hexdigest()}
                    for p, data in sorted(files.items())
                ]}
            # GitHub's tag lookup returns only published releases; drafts have no tag yet.
            if '/releases/tags/' in path:
                return copy.deepcopy(self.release) if self.release and not self.release['draft'] else None
            if path.startswith('/releases?'):
                page = int(path.split('page=')[-1]) if '&page=' in path else 1
                items = [copy.deepcopy(r) for r in ([self.release] if self.release else []) + self.extra]
                return items if page == 1 else []
            if '/git/ref/tags/' in path: return self.ref
            if '/assets?' in path: return copy.deepcopy(self.assets)
            if path.startswith('/commits/') and '/pulls' in path:
                parsed = urllib.parse.urlsplit(path)
                sha = parsed.path.removeprefix('/commits/').removesuffix('/pulls')
                pulls = self.commit_pulls.get(sha, [])
                return copy.deepcopy(pulls)
            if path.startswith('/actions/workflows/release.yml/runs'):
                return {'workflow_runs': copy.deepcopy(self.release_runs)}
            if path.startswith('/actions/runs/') and '/jobs' in path:
                parsed = urllib.parse.urlsplit(path)
                run_id = int(parsed.path.removeprefix('/actions/runs/').split('/')[0])
                jobs = self.run_jobs.get(run_id)
                if jobs is None:
                    return None
                if isinstance(jobs, dict):
                    return copy.deepcopy(jobs)
                return {'jobs': copy.deepcopy(jobs)}
            if path.startswith('/actions/runs/') and '/artifacts' in path:
                parsed = urllib.parse.urlsplit(path)
                run_id = int(parsed.path.removeprefix('/actions/runs/').removesuffix('/artifacts'))
                items = self.run_artifacts.get(run_id)
                if items is None:
                    return {'total_count': 0, 'artifacts': []}
                if isinstance(items, dict):
                    return copy.deepcopy(items)
                return {'total_count': len(items), 'artifacts': copy.deepcopy(items)}
            if path.startswith('/git/commits/'):
                sha = path.removeprefix('/git/commits/').split('?', 1)[0]
                commit = self.git_commits.get(sha)
                return copy.deepcopy(commit) if commit is not None else None
            if path.startswith('/contents/'):
                parsed = urllib.parse.urlsplit(path)
                rel = urllib.parse.unquote(parsed.path.removeprefix('/contents/'))
                ref = urllib.parse.parse_qs(parsed.query).get('ref', [''])[0]
                raw = self.files.get(ref, {}).get(rel)
                if raw is None:
                    return None
                if isinstance(raw, dict):
                    return copy.deepcopy(raw)
                raw_bytes = raw.encode('utf-8') if isinstance(raw, str) else raw
                encoded = base64.encodebytes(raw_bytes).decode('ascii')
                return {'type': 'file', 'encoding': 'base64', 'content': encoded}
            raise AssertionError(path)
        self.writes.append((method, path, body))
        if method == 'POST':
            if self.release: raise AssertionError('second draft created')
            self.release = dict(body, id=1)
        elif method == 'PATCH':
            if self.fail_publish: raise OSError('publication failed')
            self.release.update(body)
        else: raise AssertionError(method)
        return copy.deepcopy(self.release)
    def upload(self, release, path):
        if self.fail_upload == path.name: raise OSError('upload failed')
        self.uploads.append(path.name)
        asset = dict(name=path.name, size=path.stat().st_size, digest='sha256:' + r.filehash(path), state='uploaded')
        self.assets.append(asset)
        return copy.deepcopy(asset)

class ReleaseTests(unittest.TestCase):

    def test_windows_release_cargo_diagnostics_are_opt_in(self):
        parent = (r.ROOT / '.github/workflows/release.yml').read_text(encoding='utf-8')
        windows = (r.ROOT / '.github/workflows/release-windows.yml').read_text(encoding='utf-8')
        self.assertRegex(parent, r'(?m)^      cargo_diagnostics:\n        description: [^\n]+\n        type: boolean\n        default: false$')
        self.assertRegex(windows, r'(?m)^      cargo_diagnostics:\n        description: [^\n]+\n        type: boolean\n        default: false$')
        call = parent.split('\n  windows:\n', 1)[1].split('\n  publish:\n', 1)[0]
        forwarded = re.search(r"(?m)^      cargo_diagnostics: \$\{\{ github\.event_name == '([^']+)' && inputs\.cargo_diagnostics \}\}$", call)
        self.assertIsNotNone(forwarded)
        build_sections = re.split(r'^  ([a-zA-Z][\w-]*):\n', windows.split('\njobs:\n', 1)[1], flags=re.M)
        jobs = dict(zip(build_sections[1::2], build_sections[2::2]))
        for arch in ('x64', 'x86'):
            job = jobs['build-' + arch]
            build = job.split('      - name: Build ', 1)[1].split('\n      - ', 1)[0]
            gate = r"\$\{\{ inputs\.cargo_diagnostics && '([^']+)' \|\| '' \}\}"
            log = re.search(fr'(?m)^          CARGO_LOG: {gate}$', build)
            option = re.search(fr'(?m)^        run: pwsh -NoProfile -File scripts/release-pipeline\.ps1 -Phase Build -Architecture {arch} {gate}$', build)
            self.assertIsNotNone(log)
            self.assertIsNotNone(option)
            self.assertNotIn('cargo_diagnostics', job.split('      - name: Build ', 1)[0])
            for event, manual, expected in (
                ('push', True, ('', '')),
                ('workflow_dispatch', False, ('', '')),
                ('workflow_dispatch', True, ('cargo::compiler::fingerprint=trace', '-CargoVerbose')),
            ):
                with self.subTest(arch=arch, event=event, diagnostics=manual):
                    enabled = event == forwarded[1] and manual
                    self.assertEqual((log[1], option[1]) if enabled else ('', ''), expected)

    def setUp(self):
        self.folder = pathlib.Path(tempfile.mkdtemp(prefix='shanjie-release-test-'))
        # Keep scratch recoverable, including failed tests; no permanent deletion.
        self.addCleanup(self.archive)
        self.config = dict(sha='a'*40, version='0.16.0-beta.2', tag='v0.16.0-beta.2',
                           prerelease=True, recommended_stable='0.16.0',
                           build_linux=False, notes='Public release notes')
        self.api = FakeGitHub()
        self.package = self.folder / 'windows' / 'Featherkey-Windows-Setup.exe'
        self.package.parent.mkdir()
        self.package.write_bytes(b'public installer fixture')
        self.package.with_suffix('.exe.sha256').write_text(f'{r.filehash(self.package)}  {self.package.name}\n', encoding='utf-8')
        r.manifest(self.config, 'windows', self.package.parent)
    def archive(self):
        # Scratch lives in the system temp folder; failed runs print its path for inspection.
        if any(error for _, error in getattr(self._outcome, 'errors', []) if error):
            print('Kept failed release test scratch:', self.folder)
        else:
            def make_writable(func, path, _exc):
                os.chmod(path, 0o700)
                func(path)
            shutil.rmtree(self.folder, onexc=make_writable)
    def test_verify_does_not_contact_or_mutate_github(self):
        self.api.request = lambda *args: self.fail('verify mode contacted GitHub')
        self.assertFalse(r.plan(self.api, self.config, True))
        decision = r.plan_release(self.api, self.config, verify=True, event_name='workflow_dispatch')
        self.assertEqual(decision, {'run_release': True, 'run_full_tests': True, 'publish': False, 'reason': 'verify_requested'})
    def _write_repo_version_tree(self, root, version, prerelease=None, recommended_stable='0.16.0',
                                 build_linux=False, extra_cargo='', extra_channel=None, channel_override=None):
        if prerelease is None:
            prerelease = '-beta.' in version
        (root / 'windows').mkdir(parents=True, exist_ok=True)
        (root / 'ui').mkdir(parents=True, exist_ok=True)
        (root / 'docs/releases').mkdir(parents=True, exist_ok=True)
        channel_data = {
            'version': version, 'prerelease': prerelease,
            'recommended_stable': recommended_stable, 'build_linux': build_linux,
        }
        if extra_channel:
            channel_data.update(extra_channel)
        if channel_override is not None:
            channel_data = copy.deepcopy(channel_override)
        (root / 'RELEASE-CHANNEL.json').write_text(json.dumps(channel_data, indent=2) + '\n', encoding='utf-8')
        (root / 'windows/Cargo.toml').write_text(
            f'[package]\nname = "shanjie-windows"\nversion = "{version}"\nedition = "2021"\n\n'
            f'[features]\ninput-diagnostics = []\n{extra_cargo}', encoding='utf-8')
        (root / 'windows/Cargo.lock').write_text(
            f'version = 4\n\n[[package]]\nname = "shanjie-windows"\nversion = "{version}"\n', encoding='utf-8')
        (root / 'ui/Shanjie.UI.csproj').write_text(
            f'<Project Sdk="Microsoft.NET.Sdk">\n  <PropertyGroup>\n    <Version>{version}</Version>\n  </PropertyGroup>\n</Project>\n',
            encoding='utf-8')
        (root / f'docs/releases/RELEASE-NOTES-{version}.md').write_text(f'# {version}\n', encoding='utf-8')
    def _run_plan_cli(self, repo_root, sha, argv, api=None):
        output_file = self.folder / f'github-output-{len(list(self.folder.glob("github-output-*")))}.txt'
        env = {
            'GITHUB_SHA': sha,
            'GITHUB_REF_NAME': 'main',  # Simulated branch, independent of the runner's checkout.
            'GITHUB_REPOSITORY': 'tavricccc/featherkey',
            'GH_TOKEN': 'synthetic-token',
            'GITHUB_OUTPUT': str(output_file),
        }
        with mock.patch.dict(os.environ, env, clear=False), \
             mock.patch.object(sys, 'argv', ['release.py', 'plan', '--root', str(repo_root), *argv]), \
             mock.patch.object(r, 'GitHub', return_value=api if api is not None else self.api) as gh_cls:
            r.main()
        parsed = dict(line.split('=', 1) for line in output_file.read_text(encoding='utf-8').splitlines() if '=' in line)
        return parsed, gh_cls
    def _eval_parent_workflow(self, run_release, publish_requested, windows_result=None):
        parent = (r.ROOT / '.github/workflows/release.yml').read_text(encoding='utf-8')
        sections = re.split(r'^  ([A-Za-z][A-Za-z0-9-]*):\n', parent.split('\njobs:\n', 1)[1], flags=re.M)
        callers = dict(zip(sections[1::2], sections[2::2]))
        def eval_expr(raw, values):
            expr = ' '.join(raw.removeprefix('${{').removesuffix('}}').split())
            expr = expr.replace('always()', 'True')
            expr = expr.replace('&&', ' and ').replace('||', ' or ').replace('!', ' not ')
            for key, token in values:
                expr = expr.replace(key, token)
            return bool(eval(expr, {'__builtins__': {}}, {}))
        win_if = re.search(r'^    if: (.+)$', callers['windows'], re.M)[1].strip()
        pub_if = callers['publish'].split('    if: >-\n', 1)[1].split('\n    runs-on:', 1)[0].strip()
        run_str = "'true'" if run_release else "'false'"
        win_runs = eval_expr(win_if, [("needs.release.outputs.run_release", run_str)])
        actual_win_result = windows_result if windows_result is not None else ('success' if win_runs else 'skipped')
        # Skipped reusable workflows emit empty strings for all outputs in GitHub Actions.
        win_out_run = ("'true'" if run_release else "'false'") if actual_win_result == 'success' else "''"
        win_out_pub = ("'true'" if publish_requested else "'false'") if actual_win_result == 'success' else "''"
        pub_runs = eval_expr(pub_if, [
            ("needs.windows.outputs.run_release", win_out_run),
            ("needs.windows.outputs.publish", win_out_pub),
            ("needs.windows.result", repr(actual_win_result)),
        ])
        return {'windows': win_runs, 'publish': pub_runs}
    def test_check_assets_does_not_construct_a_github_client(self):
        with mock.patch.object(sys, 'argv', ['release.py', 'check', '--folder', str(self.folder)]), \
             mock.patch.object(r, 'configuration', return_value=self.config), \
             mock.patch.object(r, 'GitHub', side_effect=AssertionError('Asset readiness must not contact GitHub')):
            r.main()
        self.assertEqual(self.api.writes, [])
    def test_installer_is_also_published_under_the_legacy_name(self):
        files = r.assets_for(self.config, self.folder)
        self.assertEqual(set(files), {self.package.name, self.package.name + '.sha256', r.LEGACY_PACKAGE, r.LEGACY_PACKAGE + '.sha256'})
        legacy = self.package.with_name(r.LEGACY_PACKAGE)
        self.assertEqual(legacy.read_bytes(), self.package.read_bytes())
        # Builds before the rename check that the checksum line names the file they downloaded.
        self.assertEqual(legacy.with_name(r.LEGACY_PACKAGE + '.sha256').read_text(encoding='utf-8').strip(), f'{r.filehash(legacy)}  {r.LEGACY_PACKAGE}')
        legacy.write_bytes(b'changed after packaging')
        with self.assertRaises(ValueError):
            r.assets_for(self.config, self.folder)
    def test_check_assets_rejects_changed_packages(self):
        self.assertEqual(len(r.assets_for(self.config, self.folder)), 4)
        self.package.write_bytes(b'changed after packaging')
        with self.assertRaises(ValueError):
            r.assets_for(self.config, self.folder)
    def test_publication_output_requires_successful_required_platform_jobs(self):
        parent = (r.ROOT / '.github/workflows/release.yml').read_text(encoding='utf-8')
        sections = re.split(r'^  ([A-Za-z][A-Za-z0-9-]*):\n', parent.split('\njobs:\n', 1)[1], flags=re.M)
        callers = dict(zip(sections[1::2], sections[2::2]))
        self.assertIn('run_release: ${{ steps.release.outputs.run_release }}', callers['release'])
        self.assertIn('reason: ${{ steps.release.outputs.reason }}', callers['release'])
        self.assertIn('github.event.before', callers['release'])
        self.assertIn('pull-requests: read', callers['release'])
        self.assertIn('actions: read', callers['release'])
        self.assertIn('needs: release', callers['windows'])
        self.assertIn('uses: ./.github/workflows/release-windows.yml', callers['windows'])
        self.assertNotIn('z-linux', callers)
        self.assertIn("if: needs.release.outputs.run_release == 'true'", callers['windows'])
        self.assertIn("run_release: ${{ needs.release.outputs.run_release == 'true' }}", callers['windows'])
        publish = callers['publish']
        self.assertIn('needs: [windows]', publish)
        self.assertIn('needs.windows.outputs.artifact_name', publish)
        for run_release in [False, True]:
            for publish_requested in [False, True]:
                for windows_result in ['success', 'failure', 'cancelled', 'skipped']:
                    with self.subTest(run_release=run_release, publish=publish_requested, windows=windows_result):
                        flow = self._eval_parent_workflow(run_release, publish_requested, windows_result=windows_result)
                        self.assertEqual(flow['publish'], run_release and publish_requested and windows_result == 'success')
        windows = (r.ROOT / '.github/workflows/release-windows.yml').read_text(encoding='utf-8').split('\njobs:\n', 1)[0]
        self.assertIn('jobs.package.outputs.artifact_name', windows)
        self.assertIn('jobs.package.outputs.run_release', windows)
        self.assertIn('jobs.package.outputs.publish', windows)
        self.assertNotIn('build_linux', windows)
    def test_release_channel_prerelease_change_on_published_tag_fails_closed(self):
        before_sha, head_sha, pr_head_sha = 'c' * 40, 'e' * 40, '1' * 40
        self.api.set_merged_pr(head_sha, pr_head_sha, pr_number=140)
        for label, version, before_pre, head_pre in [
            ('beta_to_non_prerelease', '0.16.1-beta.1', True, False),
            ('stable_to_prerelease', '0.16.0', False, True),
        ]:
            with self.subTest(case=label):
                repo = self.folder / f'channel-prerelease-{label}'
                self._write_repo_version_tree(repo, version, prerelease=head_pre)
                self.api.release = dict(draft=False, id=140, tag_name='v' + version, body='published')
                self.api.set_commit_files(before_sha, version, prerelease=before_pre)
                with self.assertRaisesRegex(ValueError, 'release_channel_policy_conflict'):
                    self._run_plan_cli(repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        # Legacy before commit with mismatched prerelease flag must also fail closed, never skip.
        legacy_repo = self.folder / 'channel-prerelease-legacy'
        self._write_repo_version_tree(legacy_repo, '0.15.3', prerelease=False, recommended_stable='0.15.3')
        self.api.release = dict(draft=False, id=141, tag_name='v0.15.3', body='published')
        self.api.set_commit_files(before_sha, '0.15.3', prerelease=True, recommended_stable='0.15.1')
        with self.assertRaisesRegex(ValueError, 'release_channel_policy_conflict'):
            self._run_plan_cli(legacy_repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        # Direct compare check: prerelease difference cannot be ignored even if suffix validation were bypassed.
        with self.assertRaisesRegex(ValueError, 'release_channel_policy_conflict'):
            r.compare_release_channel_policy(
                {'version': '0.16.1-beta.1', 'prerelease': True, 'recommended_stable': '0.16.0', 'build_linux': False},
                {'version': '0.16.1-beta.1', 'prerelease': False, 'recommended_stable': '0.16.0', 'build_linux': False},
                'v0.16.1-beta.1',
            )
        self.assertEqual(self.api.writes, [])
    def test_same_version_main_push_never_builds_even_with_product_changes(self):
        # PR CI and local FULL/RELEASE cover ordinary merges; Actions builds only a new version.
        before_sha, head_sha = 'c' * 40, 'e' * 40
        repo = self.folder / 'same-version-product-change'
        self._write_repo_version_tree(repo, '0.16.1-beta.1')
        self.api.release = dict(draft=False, id=150, tag_name='v0.16.1-beta.1', body='published')
        self.api.set_commit_files(before_sha, '0.16.1-beta.1', extra_cargo='old-feature = []\n')
        def no_ci_or_tree_lookup(path):
            if path.startswith(('/actions/', '/git/trees/', '/commits/')):
                return AssertionError(f'unexpected post-merge verification lookup: {path}')
            return None
        self.api.fail_get = no_ci_or_tree_lookup
        outputs, _ = self._run_plan_cli(repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        self.assertEqual((outputs['run_release'], outputs['run_full_tests'], outputs['publish'], outputs['reason']),
                         ('false', 'false', 'false', 'existing_published_tag_no_release_needed'))
        self.assertEqual(self.api.writes, [])
    def test_ci_skips_documentation_only_pull_requests(self):
        workflow = (r.ROOT / '.github/workflows/ci.yml').read_text(encoding='utf-8')
        trigger = workflow.split('\non:\n', 1)[1].split('\npermissions:', 1)[0]
        self.assertIn("    paths-ignore:\n      - '*.md'\n      - 'docs/**'\n"
                      "      - '.github/ISSUE_TEMPLATE/**'\n      - '.github/pull_request_template.md'\n", trigger)
        self.assertIn('  workflow_dispatch:', trigger)
        jobs = re.findall(r'^  ([A-Za-z][A-Za-z0-9-]*):\n', workflow.split('\njobs:\n', 1)[1], flags=re.M)
        self.assertEqual(jobs, ['unit-tests'])
        self.assertIn('pwsh -File scripts/test.ps1 -Level CI -CiSafe', workflow)
        # Shipped licence and data notices are not documentation-only.
        self.assertNotIn('LICENSES', trigger)
    def test_release_channel_recommended_stable_change_on_published_tag_fails_closed(self):
        repo = self.folder / 'channel-recommended-stable'
        before_sha, head_sha, pr_head_sha = 'c' * 40, 'e' * 40, '1' * 40
        self._write_repo_version_tree(repo, '0.16.1-beta.1', recommended_stable='0.16.1')
        self.api.release = dict(draft=False, id=142, tag_name='v0.16.1-beta.1', body='published beta.1')
        self.api.set_commit_files(before_sha, '0.16.1-beta.1', recommended_stable='0.16.0')
        self.api.set_merged_pr(head_sha, pr_head_sha, pr_number=142)
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*recommended_stable.*bump to a new version'):
            self._run_plan_cli(repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        self.assertEqual(self.api.writes, [])
    def test_release_channel_refuses_enabling_linux(self):
        repo = self.folder / 'channel-build-linux'
        self._write_repo_version_tree(repo, '0.16.1-beta.1', build_linux=True)
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*build_linux must be false'):
            self._run_plan_cli(repo, 'e' * 40, ['--event-name', 'workflow_dispatch', '--verify'])
        self.assertEqual(self.api.writes, [])
    def test_release_channel_unknown_field_on_published_tag_fails_closed(self):
        before_sha, head_sha, pr_head_sha = 'c' * 40, 'e' * 40, '1' * 40
        self.api.release = dict(draft=False, id=144, tag_name='v0.16.1-beta.1', body='published beta.1')
        self.api.set_merged_pr(head_sha, pr_head_sha, pr_number=144)
        # Unknown field added in current commit.
        repo = self.folder / 'channel-unknown-current'
        self._write_repo_version_tree(repo, '0.16.1-beta.1', extra_channel={'rollout_tier': 'canary'})
        self.api.set_commit_files(before_sha, '0.16.1-beta.1')
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*unknown.*rollout_tier'):
            self._run_plan_cli(repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        # Direct plan_release call with extra unknown key must also fail closed.
        config_with_unknown = dict(self.config, rollout_tier='canary')
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*unknown.*rollout_tier'):
            r.plan_release(self.api, config_with_unknown, verify=False, event_name='push', before=before_sha)
        # Unknown field present in before commit must also fail closed.
        repo_clean = self.folder / 'channel-unknown-before'
        self._write_repo_version_tree(repo_clean, '0.16.1-beta.1')
        self.api.set_commit_files(before_sha, '0.16.1-beta.1', extra_channel={'legacy_flag': True})
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*unknown.*legacy_flag'):
            self._run_plan_cli(repo_clean, head_sha, ['--event-name', 'push', '--before', before_sha])
        self.assertEqual(self.api.writes, [])
    def test_release_channel_other_non_version_setting_changes_fail_closed(self):
        before_sha, head_sha, pr_head_sha = 'c' * 40, 'e' * 40, '1' * 40
        self.api.release = dict(draft=False, id=145, tag_name='v0.16.1-beta.1', body='published beta.1')
        self.api.set_merged_pr(head_sha, pr_head_sha, pr_number=145)
        # Multiple non-version settings changed together.
        repo_multi = self.folder / 'channel-multi-change'
        self._write_repo_version_tree(repo_multi, '0.16.1', prerelease=False, recommended_stable='0.16.1')
        self.api.release = dict(draft=False, id=145, tag_name='v0.16.1', body='published')
        self.api.set_commit_files(before_sha, '0.16.1', prerelease=True, recommended_stable='0.16.0')
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict'):
            self._run_plan_cli(repo_multi, head_sha, ['--event-name', 'push', '--before', before_sha])
        # Missing required non-version field or invalid value fails closed.
        repo_missing = self.folder / 'channel-missing-field'
        self._write_repo_version_tree(repo_missing, '0.16.1-beta.1', channel_override={
            'version': '0.16.1-beta.1', 'prerelease': True, 'build_linux': False,
        })
        with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*missing.*recommended_stable'):
            self._run_plan_cli(repo_missing, head_sha, ['--event-name', 'push', '--before', before_sha])
        # Generic full-object comparison: even if a future non-version policy key is allowlisted, changing it fails closed.
        extended_keys = r.RELEASE_CHANNEL_KEYS | {'update_channel_note'}
        with mock.patch.object(r, 'RELEASE_CHANNEL_KEYS', extended_keys):
            repo_ext = self.folder / 'channel-future-setting'
            self._write_repo_version_tree(repo_ext, '0.16.1-beta.1', extra_channel={'update_channel_note': 'hotfix'})
            self.api.set_commit_files(before_sha, '0.16.1-beta.1', extra_channel={'update_channel_note': 'default'})
            with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*update_channel_note'):
                self._run_plan_cli(repo_ext, head_sha, ['--event-name', 'push', '--before', before_sha])
            # Strict type comparison: False vs 0 must not be treated as equal.
            repo_type = self.folder / 'channel-future-type'
            self._write_repo_version_tree(repo_type, '0.16.1-beta.1', extra_channel={'update_channel_note': 0})
            self.api.set_commit_files(before_sha, '0.16.1-beta.1', extra_channel={'update_channel_note': False})
            with self.assertRaisesRegex(ValueError, r'release_channel_policy_conflict.*update_channel_note'):
                self._run_plan_cli(repo_type, head_sha, ['--event-name', 'push', '--before', before_sha])
        self.assertEqual(self.api.writes, [])
    def test_github_download_artifact_strips_authorization_on_redirect(self):
        client = r.GitHub('tavricccc/featherkey', 'secret-token')
        redirect_url = 'https://pipelines.actions.githubusercontent.com/signed-zip'
        captured_requests = []
        class FakeResponse(io.BytesIO):
            def __enter__(self): return self
            def __exit__(self, *args): self.close()
        class FakeOpener:
            def open(self, req, timeout=60):
                captured_requests.append(('api', req.full_url, dict(req.header_items())))
                raise urllib.error.HTTPError(
                    req.full_url, 302, 'Found', {'Location': redirect_url}, io.BytesIO(b'')
                )
        def fake_urlopen(req, timeout=60):
            captured_requests.append(('blob', req.full_url, dict(req.header_items())))
            return FakeResponse(b'PK-zip-bytes')
        with mock.patch.object(r.urllib.request, 'build_opener', return_value=FakeOpener()), \
             mock.patch.object(r.urllib.request, 'urlopen', side_effect=fake_urlopen):
            data = client.download_artifact(15211522986)
        self.assertEqual(data, b'PK-zip-bytes')
        self.assertEqual(captured_requests[0][1], 'https://api.github.com/repos/tavricccc/featherkey/actions/artifacts/15211522986/zip')
        self.assertIn('Authorization', captured_requests[0][2])
        self.assertEqual(captured_requests[1][1], redirect_url)
        self.assertNotIn('Authorization', captured_requests[1][2])
        class MissingOpener:
            def open(self, req, timeout=60):
                raise urllib.error.HTTPError(req.full_url, 404, 'Not Found', {}, io.BytesIO(b''))
        with mock.patch.object(r.urllib.request, 'build_opener', return_value=MissingOpener()):
            self.assertIsNone(client.download_artifact(15211522986))
        class ForbiddenOpener:
            def open(self, req, timeout=60):
                raise urllib.error.HTTPError(req.full_url, 403, 'Forbidden', {}, io.BytesIO(b''))
        with mock.patch.object(r.urllib.request, 'build_opener', return_value=ForbiddenOpener()):
            with self.assertRaises(urllib.error.HTTPError):
                client.download_artifact(15211522986)
    def test_pr139_version_bump_to_new_tag_runs_full_release_and_publishes(self):
        repo = self.folder / 'pr139'
        before_sha, head_sha = 'e' * 40, 'f' * 40
        self._write_repo_version_tree(repo, '0.16.1-beta.2', extra_cargo='rerank-timing = []\n')
        self.api.set_commit_files(before_sha, '0.16.1-beta.1', extra_cargo='rerank-timing = []\n')
        self.api.set_merged_pr(head_sha, '6'*40, pr_number=139, base_sha=before_sha)
        with mock.patch.dict(os.environ, {'GITHUB_REF_NAME': 'pr/release-workflow-parallelization'}):
            outputs, _ = self._run_plan_cli(repo, head_sha, ['--event-name', 'push', '--before', before_sha])
        self.assertEqual(outputs, {
            'tag': 'v0.16.1-beta.2',
            'run_release': 'true',
            'run_full_tests': 'true',
            'reuse_source_commit': before_sha,
            'publish': 'true',
            'reason': 'new_release_required',
        })
        self.assertEqual(
            self._eval_parent_workflow(True, True),
            {'windows': True, 'publish': True},
        )
    def test_new_version_direct_push_cannot_publish_without_merged_pr_source(self):
        before='6'*40
        self.api.set_commit_files(before,'0.16.0-beta.1')
        decision=r.plan_release(self.api,self.config,event_name='push',before=before)
        self.assertEqual((decision['run_release'],decision['run_full_tests'],decision['publish']),(True,True,False))
    def test_new_version_with_unreadable_before_keeps_full_release_without_reuse(self):
        head='6'*40
        config=dict(self.config,sha=head)
        self.api.set_merged_pr(head,'7'*40,base_sha='e'*40)
        for label,before in [('missing_404','d'*40),('zero_sha','0'*40)]:
            with self.subTest(case=label):
                decision=r.plan_release(self.api,config,event_name='push',before=before)
                self.assertEqual((decision['run_release'],decision['run_full_tests'],decision['publish'],decision['reason']),
                                 (True,True,True,'new_release_required'))
                self.assertNotIn('reuse_source_commit',decision)
                self.assertIn('before_commit_unavailable',decision['reuse_detail'])
    def test_push_with_foreign_draft_verifies_without_touching_it(self):
        self.api.release=dict(id=7,draft=True,tag_name=self.config['tag'],target_commitish='9'*40,
                              body='notes\n\n'+r.marker(dict(self.config,sha='9'*40)))
        decision=r.plan_release(self.api,self.config,event_name='push',before='b'*40)
        self.assertEqual((decision['run_release'],decision['run_full_tests'],decision['publish'],decision['reason']),
                         (True,True,False,'draft_source_differs_release_unpublished'))
        self.assertEqual(self.api.writes,[])
        with self.assertRaisesRegex(ValueError,'Draft source is missing or differs'):
            r.plan_release(self.api,self.config,event_name='workflow_dispatch')
    def test_manual_verify_runs_full_acceptance_even_when_tag_is_published(self):
        repo = self.folder / 'manual-verify'
        self._write_repo_version_tree(repo, '0.16.1-beta.2')
        self.api.release = dict(draft=False, id=139, tag_name='v0.16.1-beta.2', body='published beta.2')
        self.api.request = lambda *args: self.fail('verify mode must not contact GitHub')
        outputs, gh_cls = self._run_plan_cli(repo, 'a' * 40, ['--event-name', 'workflow_dispatch', '--verify'])
        gh_cls.assert_not_called()
        self.assertEqual(outputs, {
            'tag': 'v0.16.1-beta.2',
            'run_release': 'true',
            'run_full_tests': 'true',
            'reuse_source_commit': '',
            'publish': 'false',
            'reason': 'verify_requested',
        })
        self.assertEqual(
            self._eval_parent_workflow(True, False),
            {'windows': True, 'publish': False},
        )
    def test_manual_publish_on_published_tag_does_not_rerun_release(self):
        repo = self.folder / 'manual-publish-existing'
        self._write_repo_version_tree(repo, '0.16.1-beta.2')
        self.api.release = dict(draft=False, id=139, tag_name='v0.16.1-beta.2', body='published beta.2')
        outputs, _ = self._run_plan_cli(repo, 'a' * 40, ['--event-name', 'workflow_dispatch'])
        self.assertEqual(outputs, {
            'tag': 'v0.16.1-beta.2',
            'run_release': 'false',
            'run_full_tests': 'false',
            'reuse_source_commit': '',
            'publish': 'false',
            'reason': 'existing_published_tag_no_release_needed',
        })
    def test_version_change_pointing_to_existing_published_tag_is_refused(self):
        before_sha = 'b' * 40
        self.api.release = dict(draft=False, id=99, tag_name=self.config['tag'], body='already published')
        for before_version in ['0.16.0-beta.1', '0.16.1-beta.1']:
            with self.subTest(before_version=before_version):
                self.api.set_commit_files(before_sha, before_version)
                with self.assertRaisesRegex(ValueError, 'version_tag_conflict'):
                    r.plan_release(self.api, self.config, verify=False, event_name='push', before=before_sha)
        self.assertEqual(self.api.writes, [])
    def test_same_source_draft_release_runs_and_resumes_in_plan(self):
        self.api.release = dict(
            id=7, draft=True, tag_name=self.config['tag'],
            target_commitish=self.config['sha'],
            body='Public release notes\n\n' + r.marker(self.config),
        )
        for event_name, before in [('push', 'b' * 40), ('workflow_dispatch', '')]:
            with self.subTest(event_name=event_name):
                decision = r.plan_release(self.api, self.config, verify=False, event_name=event_name, before=before)
                self.assertEqual(decision, {'run_release': True, 'run_full_tests': True, 'publish': True, 'reason': 'draft_release_resume_required'})
    def test_plan_api_failure_fails_closed_without_skipping(self):
        http_502 = urllib.error.HTTPError('https://api.github.com/repos/o/r/releases/tags/v0.16.0-beta.2', 502, 'Bad Gateway', {}, None)
        self.api.fail_get = lambda path: http_502 if '/releases/tags/' in path else None
        with self.assertRaises(urllib.error.HTTPError):
            r.plan_release(self.api, self.config, verify=False, event_name='push', before='b' * 40)
        self.api.fail_get = None
        self.api.release = dict(draft=False, id=1, tag_name=self.config['tag'], body='published')
        self.api.fail_get = lambda path: OSError('network down') if path.startswith('/contents/') else None
        with self.assertRaises(OSError):
            r.plan_release(self.api, self.config, verify=False, event_name='push', before='b' * 40)
    def test_unavailable_before_commit_fails_closed_on_published_tag(self):
        self.api.release = dict(draft=False, id=1, tag_name=self.config['tag'], body='published')
        missing_sha = 'd' * 40
        for label, before in [
            ('empty', ''),
            ('zero_sha', '0' * 40),
            ('invalid_sha', 'not-a-commit'),
            ('missing_404', missing_sha),
        ]:
            with self.subTest(case=label):
                with self.assertRaisesRegex(ValueError, 'before_commit_unavailable'):
                    r.plan_release(self.api, self.config, verify=False, event_name='push', before=before)
        # Corrupted or mismatched version metadata at before commit must also fail closed.
        bad_sha = 'e' * 40
        self.api.set_commit_files(bad_sha, self.config['version'])
        self.api.files[bad_sha]['ui/Shanjie.UI.csproj'] = '<Project><PropertyGroup><Version>0.16.9</Version></PropertyGroup></Project>'
        with self.assertRaisesRegex(ValueError, 'before_commit_unavailable'):
            r.plan_release(self.api, self.config, verify=False, event_name='push', before=bad_sha)
        self.api.files[bad_sha]['ui/Shanjie.UI.csproj'] = {'type': 'file', 'encoding': 'none', 'content': 'raw'}
        with self.assertRaisesRegex(ValueError, 'before_commit_unavailable'):
            r.plan_release(self.api, self.config, verify=False, event_name='push', before=bad_sha)
        with self.assertRaisesRegex(ValueError, 'Unsupported release plan event'):
            r.plan_release(self.api, self.config, verify=False, event_name='pull_request', before='b' * 40)
    def test_windows_release_jobs_keep_their_gates(self):
        jobs = {}
        for name in ['release-windows.yml']:
            workflow = (r.ROOT / '.github/workflows' / name).read_text(encoding='utf-8')
            sections = re.split(r'^  ([A-Za-z][A-Za-z0-9-]*):\n', workflow.split('\njobs:\n', 1)[1], flags=re.M)
            platform = dict(zip(sections[1::2], sections[2::2]))
            self.assertFalse(set(jobs) & set(platform))
            jobs.update(platform)
        dependencies = {}
        for name, body in jobs.items():
            match = re.search(r'^    needs: (.+)$', body, re.M)
            dependencies[name] = [job.strip() for job in match[1].strip('[]').split(',')] if match else []
        levels = {}
        while len(levels) < len(jobs):
            ready = {name: 1 + max((levels[parent] for parent in parents), default=0)
                     for name, parents in dependencies.items()
                     if name not in levels and all(parent in levels for parent in parents)}
            self.assertTrue(ready, 'Workflow dependencies must be complete and acyclic')
            levels.update(ready)
        self.assertEqual(levels['package'], 5)
        self.assertNotIn('release-ready', jobs)
        self.assertIn('name: CTest', jobs['seal'])
        self.assertIn('name: ${{ matrix.name }}', jobs['CTest'])
        self.assertIn('fromJSON(needs.seal.outputs.matrix)', jobs['CTest'])
        self.assertIn('max-parallel: 12', jobs['CTest'])
        self.assertIn('Upload FAST and x64 Cargo group evidence', jobs['seal'])
        self.assertIn('fail-fast: true', jobs['CTest'])
        self.assertIn("matrix.phase == 'Core' && 'Shard' || 'Verify'", jobs['CTest'])
        self.assertEqual(dependencies['aggregate'], ['CTest'])
        self.assertFalse(any(name.startswith('z-linux') for name in jobs))
    def test_first_publication_is_draft_until_both_assets_verify(self):
        r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes[0][2]['draft'], True)
        self.assertFalse(self.api.release['draft'])
        self.assertTrue(self.api.release['prerelease'])
        self.assertEqual(self.api.writes[-1][2]['make_latest'], 'false')
        self.assertEqual(len(self.api.uploads), 4)
    def test_partial_upload_and_whole_workflow_retry_resume(self):
        self.api.fail_upload = self.package.name + '.sha256'
        with self.assertRaises(OSError): r.publish(self.api, self.config, self.folder)
        self.assertTrue(self.api.release['draft'])
        self.assertTrue(r.plan(self.api, self.config, False))
        self.api.fail_upload = None
        r.publish(self.api, self.config, self.folder)
        self.assertEqual(len(self.api.uploads), 4)
        self.assertEqual(sum(m == 'POST' for m, _, _ in self.api.writes), 1)
        self.assertFalse(self.api.release['draft'])
    def test_publication_failure_retries_without_reuploading(self):
        self.api.fail_publish = True
        with self.assertRaises(OSError): r.publish(self.api, self.config, self.folder)
        self.assertTrue(self.api.release['draft'])
        self.api.fail_publish = False
        r.publish(self.api, self.config, self.folder)
        self.assertEqual(len(self.api.uploads), 4)
    def test_published_release_is_never_modified(self):
        self.api.release = dict(draft=False, id=1, body='existing public release')
        self.assertFalse(r.plan(self.api, self.config, False))
        r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes, [])
        self.assertEqual(self.api.uploads, [])
    def test_foreign_or_unmarked_draft_cannot_be_resumed(self):
        for body in ['', '<!-- shanjie-release-source:' + 'b'*40 + ' -->']:
            self.api.release = dict(draft=True, body=body, target_commitish=self.config['sha'], tag_name=self.config['tag'])
            with self.assertRaises(ValueError): r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes, [])
    def test_existing_tag_for_another_source_is_refused(self):
        self.api.ref = {'object': {'type': 'commit', 'sha': 'b'*40}}
        with self.assertRaises(ValueError): r.plan(self.api, self.config, False)
        self.assertEqual(self.api.writes, [])
    def test_incomplete_platforms_do_not_create_a_draft(self):
        (self.package.parent / 'release-source.json').unlink()
        with self.assertRaises(ValueError): r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes, [])
    def test_changed_artifacts_do_not_create_a_draft(self):
        self.package.write_bytes(b'changed')
        with self.assertRaises(ValueError): r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes, [])
    def test_conflicting_remote_asset_stays_private_without_overwrite(self):
        self.api.fail_publish = True
        with self.assertRaises(OSError): r.publish(self.api, self.config, self.folder)
        self.api.fail_publish = False
        self.api.assets[0]['digest'] = 'sha256:' + '0'*64
        count = len(self.api.writes)
        with self.assertRaises(ValueError): r.publish(self.api, self.config, self.folder)
        self.assertEqual(len(self.api.writes), count)
        self.assertEqual(len(self.api.uploads), 4)
        self.assertTrue(self.api.release['draft'])
    def test_draft_found_only_by_listing_is_resumed_not_recreated(self):
        self.api.fail_upload = self.package.name + '.sha256'
        with self.assertRaises(OSError): r.publish(self.api, self.config, self.folder)
        self.api.fail_upload = None
        r.publish(self.api, self.config, self.folder)  # the fake refuses a second POST
        self.assertEqual(sum(m == 'POST' for m, _, _ in self.api.writes), 1)
        self.assertFalse(self.api.release['draft'])
    def test_two_drafts_for_one_tag_require_review(self):
        body = 'notes ' + r.marker(self.config)
        self.api.release = dict(id=1, draft=True, body=body, target_commitish=self.config['sha'], tag_name=self.config['tag'])
        self.api.extra = [dict(self.api.release, id=2)]
        with self.assertRaises(ValueError): r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes, [])
    def test_stable_channel_becomes_latest_only_after_verification(self):
        self.config['prerelease'] = False
        r.publish(self.api, self.config, self.folder)
        self.assertEqual(self.api.writes[-1][2]['make_latest'], 'true')

class ReleaseEvidenceTests(unittest.TestCase):
    """Offline provenance/equivalence fixtures; these are not product acceptance."""
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='release-evidence-')
        self.addCleanup(self.temp.cleanup)
        self.root = pathlib.Path(self.temp.name)
        self.old_commit, self.new_commit = '1'*40, '2'*40
        self.snapshot_id = 'a'*32
        event=self.root/'event.json';event.write_text(json.dumps(dict(before=self.old_commit)))
        event_env=mock.patch.dict(os.environ,dict(GITHUB_EVENT_PATH=str(event)))
        event_env.start();self.addCleanup(event_env.stop)
        self.api = FakeGitHub()
        self.api.set_commit_files(self.old_commit, '0.16.1-beta.1')
        self.api.set_commit_files(self.new_commit, '0.16.1-beta.2')
        workflow=b'trusted release workflow\n'
        for commit in (self.old_commit,self.new_commit):
            self.api.files[commit]['.github/workflows/release.yml']=workflow
        (self.root/'.github/workflows').mkdir(parents=True)
        (self.root/'.github/workflows/release.yml').write_bytes(workflow)
        self.fp = ev.remote_fingerprint(self.api, self.old_commit)
        self.assertEqual(self.fp, ev.remote_fingerprint(self.api, self.new_commit))
        self.environment = {
            'ImageVersion': '20261128.1', 'ImageOS': 'win2025', 'os': '10.0.26100',
            'machine': 'AMD64', 'workspace': 'D:/a/shanjie/shanjie', 'rustc': 'rustc fixture',
            'cargo': 'cargo fixture', 'cmake': 'cmake fixture', 'pwsh': 'pwsh fixture',
            'logical_processors': 4, 'native_toolchain': 'one toolchain',
            'system_dlls': {'ntdll.dll': 'd'*64},
            'cpu_id':'cpu-id', 'cpu_name':'CPU virtualized', 'cpu_max_clock_mhz':3000,
            'memory_total_bytes':16*1024**3, 'memory_available_bytes':10*1024**3,
            'background_cpu_percent':8, 'timing_runner_class':None,
        }
        names = ['core','engine_pred_async','engine_cap','engine_lm','engine_replay','engine_newword','kn_tiny'] + [f'suite_{i}' for i in range(33)]
        binaries = [{'name': n, 'executable': f'test/core/{n}.exe', 'cases': [n+'::case']} for n in names]
        shards = [{'id':'cap','tests':['engine_cap']},
                  {'id':'mixed','tests':['core','engine_pred_async'] + [n for n in names if n.startswith('suite_')]},
                  {'id':'share','tests':['kn_tiny']},
                  {'id':'latency','tests':['engine_lm','engine_replay','engine_newword']}]
        self.bundle = dict(schema=1, commit=self.old_commit, source_fingerprint='f'*64,
                           toolchain='same Rust, MSVC, SDK and Cargo build settings',
                           source_key='e'*64, manifest_directory='D:/a/shanjie/build/test/core',
                           skip_arguments=['--skip','online_only'], binaries=binaries, shards=shards,
                           files={b['executable']: ev.sha256(b['name'].encode()) for b in binaries})
        self.files = {'source-bundle.json': json.dumps(self.bundle).encode()}
        snapshot = dict(schema=1, id=self.snapshot_id,
                        source=dict(commit=self.old_commit, version='0.16.1-beta.1', clean=True),
                        files={'core-tests/'+p: d for p,d in self.bundle['files'].items()})
        snapshot['files']['core-tests/bundle.json'] = ev.sha256(self.files['source-bundle.json'])
        self.files['source-snapshot.json'] = json.dumps(snapshot).encode()
        seal = ev.sha256(self.files['source-snapshot.json'])
        prefix = f'build/reports/release-parallel-{self.snapshot_id}'
        for shard in shards:
            rows = []
            for name in shard['tests']:
                stdout = f'test {name}::case ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n'.encode()
                self.files[f'{prefix}/core/{shard["id"]}/{name}.txt'] = stdout
                self.files[f'{prefix}/core/{shard["id"]}/{name}.err'] = b''
                threads = 1 if name.startswith(('engine_lm','engine_replay','engine_newword')) else 4
                rows.append(dict(name=name, status='passed', exit_code=0, executed=True, reused=False,
                                 evidence_mode='executed', duration_seconds=1.25, threads=threads, processes=1,
                                 arguments=self.bundle['skip_arguments']+[f'--test-threads={threads}'],
                                 executable_sha256=self.bundle['files'][f'test/core/{name}.exe'],
                                 stdout=name+'.txt', stderr=name+'.err', stdout_sha256=ev.sha256(stdout), stderr_sha256=ev.sha256(b'')))
            receipt = dict(schema=1, shard=shard['id'], status='passed', commit=self.old_commit,
                           snapshot_id=self.snapshot_id, snapshot_sha256=seal,
                           bundle_sha256=ev.sha256(self.files['source-bundle.json']), run_id='100',
                           environment=self.environment, results=rows)
            self.files[f'{prefix}/core/{shard["id"]}/receipt.json'] = json.dumps(receipt).encode()
        ctest, selection, results, verification = [], [], [], []
        for preset, name, directory in [('windows-x64','full.dist-data','verify-x64'),
                                        ('windows-x86','release.rust.windows.x86','verify-x86'),
                                        ('windows-x64','full.core-suite','core-junit'),
                                        ('windows-x64','release.package','package-junit')]:
            key = f'{prefix}/{directory}/junit.xml'
            self.files[key] = f'<testsuite><testcase name="{name}" status="run" time="1"/></testsuite>'.encode()
            ctest.append(dict(preset=preset, junit=key, snapshot_id=self.snapshot_id, snapshot_sha256=seal))
            selection.append(dict(preset=preset, name=name))
            results.append(dict(preset=preset, name=name, status='passed', evidence_mode='executed'))
            if directory.startswith('verify-'):
                verification.append(dict(architecture=directory.split('-')[1], root=f'{prefix}/{directory}',
                                         status='passed', commit=self.old_commit, snapshot_id=self.snapshot_id,snapshot_sha256=seal, run_id='100',
                                         files={'junit.xml':ev.sha256(self.files[key])}))
                self.files[f'{prefix}/{directory}/evidence.json']=json.dumps(verification[-1]).encode()
        permit = dict(schema=4, status='tests-passed', release=dict(snapshot_sha256=seal,candidate_id=self.snapshot_id),selection=dict(selected=selection[:-1]))
        self.files[f'{prefix}/packaging-permit.json'] = json.dumps(permit).encode()
        report = dict(schema=4, level='RELEASE', ci_safe=True, status='passed', commit=self.old_commit, version='0.16.1-beta.1',worktree_dirty=False,
                      parallel=dict(run_id='100', core_evidence=f'{prefix}/core', verification=verification),
                      release=dict(candidate_id=self.snapshot_id, snapshot_sha256=seal, architectures=['x64','x86'],packaging_permit=f'{prefix}/packaging-permit.json'),
                      subcases=[dict(name='synthetic-harness',status='passed',attempts=[dict(status='passed')])],
                      ctest=ctest, results=results, selection=dict(selected=selection))
        self.report_key = f'{prefix}/report.json'
        self.files[self.report_key] = json.dumps(report).encode()
        self.att = dict(schema=1, scope='complete-ci-safe-release', evidence_mode='executed',
                        version='0.16.1-beta.1',workflow_sha256=ev.sha256(workflow),
                        test_inventory=[dict(preset=r['preset'],name=r['name'],evidence_mode='executed') for r in results],
                        repository=self.api.repository, commit=self.old_commit, tree='b'*40,
                        test_input_fingerprint=self.fp, snapshot_id=self.snapshot_id, snapshot_sha256=seal,
                        run_id=100, run_attempt=1, required_jobs=list(ev.REQUIRED_JOBS), report=self.report_key)
        self.api.release_runs = [dict(id=100, run_attempt=1, event='push', head_branch='main', head_sha=self.old_commit,
                                     repository=dict(full_name=self.api.repository, id=self.api.repository_id),
                                     head_repository=dict(full_name=self.api.repository), path='.github/workflows/release.yml',
                                     status='completed', conclusion='success')]
        self.api.run_jobs[100] = [dict(name=n, status='completed', conclusion='success', run_attempt=1) for n in ev.REQUIRED_JOBS]
        self.api.git_commits[self.old_commit] = dict(sha=self.old_commit, tree=dict(sha='b'*40))
        self.repack()

    def repack(self):
        self.att['files'] = {p: ev.sha256(data) for p,data in self.files.items()}
        buffer=io.BytesIO()
        with zipfile.ZipFile(buffer,'w',zipfile.ZIP_DEFLATED) as archive:
            for p,data in self.files.items(): archive.writestr(p,data)
            archive.writestr('attestation.json',json.dumps(self.att))
        self.raw=buffer.getvalue()
        self.api.artifact_zips[1000]=self.raw
        self.api.run_artifacts[100]=[dict(id=1000,name='release-test-attestation-100-1',expired=False,
                                        digest='sha256:'+ev.sha256(self.raw),workflow_run=dict(
                                            id=100,repository_id=self.api.repository_id,head_repository_id=self.api.repository_id,
                                            head_sha=self.old_commit,head_branch='main'))]

    def prepare(self):
        self.new_bundle = copy.deepcopy(self.bundle);self.new_bundle['commit']=self.new_commit
        bundle_root=self.root/'current-core';bundle_root.mkdir(exist_ok=True)
        (bundle_root/'bundle.json').write_text(json.dumps(self.new_bundle))
        (self.root/'RELEASE-CHANNEL.json').write_text(json.dumps(dict(version='0.16.1-beta.2',build_linux=False)))
        with mock.patch.dict(os.environ,dict(GITHUB_EVENT_NAME='push',GITHUB_REF='refs/heads/main')), \
             mock.patch.object(ev,'local_fingerprint',return_value=self.fp), \
             mock.patch.object(ev.subprocess,'check_output',return_value=self.new_commit):
            eligible=ev.prepare(self.api,self.root,self.old_commit,bundle_root,self.root/'snapshot/ci-reuse')
        dest=self.root/'snapshot/core-tests';dest.mkdir(parents=True,exist_ok=True)
        (dest/'bundle.json').write_text(json.dumps(self.new_bundle))
        return eligible

    def test_future_version_full_source_and_exact_inputs_permit_only_proven_reuse(self):
        self.assertEqual(self.prepare(), sorted(b['name'] for b in self.bundle['binaries']))
        source=self.root/'snapshot/ci-reuse/source.zip'
        self.assertEqual(source.read_bytes(),self.raw)
        output=self.root/'current-results';output.mkdir()
        row=ev.reuse_row(self.root/'snapshot','kn_tiny',self.environment,output)
        self.assertEqual((row['evidence_mode'],row['executed'],row['reused']),('reused',False,True))
        self.assertEqual((row['source']['run_id'],row['source']['run_attempt'],row['source']['commit']),(100,1,self.old_commit))
        self.assertEqual(row['source']['artifact_digest'],'sha256:'+ev.sha256(self.raw))
        self.assertEqual(source.read_bytes(),self.raw)
        evidence=self.root/'core/share';evidence.mkdir(parents=True)
        (evidence/'receipt.json').write_text(json.dumps(dict(environment=self.environment,results=[row])))
        ev.check_current_core(self.root,self.root/'snapshot',evidence.parent)
        row['source']['run_attempt']=2
        (evidence/'receipt.json').write_text(json.dumps(dict(environment=self.environment,results=[row])))
        with self.assertRaises(ValueError):ev.check_current_core(self.root,self.root/'snapshot',evidence.parent)

    def test_full_main_attestation_writer_preserves_original_receipts_and_rejects_local(self):
        for path,data in self.files.items():
            if path.startswith('build/reports/'):
                dest=self.root/path;dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(data)
        snapshot=self.root/'build/release-snapshots'/self.snapshot_id
        (snapshot/'core-tests').mkdir(parents=True)
        (snapshot/'snapshot.json').write_bytes(self.files['source-snapshot.json'])
        (snapshot/'core-tests/bundle.json').write_bytes(self.files['source-bundle.json'])
        (self.root/'UPSTREAM.json').write_text(json.dumps(dict(commit='3'*40)))
        (self.root/'MODEL-SOURCES.json').write_text('{}')
        env=dict(GITHUB_ACTIONS='true',GITHUB_EVENT_NAME='push',GITHUB_REF='refs/heads/main',
                 GITHUB_REPOSITORY=self.api.repository,GITHUB_RUN_ID='100',GITHUB_RUN_ATTEMPT='1')
        output=self.root/'written'
        with mock.patch.dict(os.environ,env),mock.patch.object(ev,'local_fingerprint',return_value=self.fp),mock.patch.object(ev.subprocess,'check_output',return_value='b'*40):
            self.assertTrue(ev.create(self.root,self.snapshot_id,output))
        for path,data in self.files.items():self.assertEqual((output/path).read_bytes(),data)
        with mock.patch.dict(os.environ,dict(env,GITHUB_ACTIONS='false')):
            with self.assertRaises(ValueError):ev.create(self.root,self.snapshot_id,self.root/'local-rejected')

    def test_pr139_historical_source_without_new_attestation_requires_full(self):
        self.api.run_artifacts[100]=[]
        with self.assertRaisesRegex(ValueError,'attestation missing'):self.prepare()
        self.assertFalse((self.root/'snapshot/ci-reuse/source.json').exists())

    def test_source_run_identity_attempt_status_and_jobs_are_mandatory(self):
        original=copy.deepcopy(self.api.release_runs[0])
        for field,value in [('event','pull_request'),('head_branch','feature'),('head_sha',self.new_commit),
                            ('status','in_progress'),('conclusion','failure'),('conclusion','cancelled'),
                            ('path','.github/workflows/ci.yml'),('repository',dict(full_name='foreign/fork')),
                            ('head_repository',dict(full_name='foreign/fork')),('run_attempt',2)]:
            with self.subTest(field=field,value=value):
                self.api.release_runs[0]=dict(original,**{field:value})
                with self.assertRaises((ValueError,KeyError)):ev.fetch_source(self.api,self.old_commit)
        self.api.release_runs[0]=original
        for conclusion in ('skipped','failure','cancelled'):
            self.api.run_jobs[100][-1]['conclusion']=conclusion
            with self.assertRaises(ValueError):ev.fetch_source(self.api,self.old_commit)
        self.api.run_jobs[100][-1]['conclusion']='success'
        self.api.run_jobs[100].pop(1)
        with self.assertRaises(ValueError):ev.fetch_source(self.api,self.old_commit)

    def test_artifact_provenance_expiry_and_digest_are_mandatory(self):
        original=copy.deepcopy(self.api.run_artifacts[100][0])
        mutations=[dict(expired=True),dict(digest=None),dict(digest='sha256:'+'0'*64),dict(name='old-format'),
                   dict(workflow_run=dict(original['workflow_run'],id=99)),
                   dict(workflow_run=dict(original['workflow_run'],repository_id=99)),
                   dict(workflow_run=dict(original['workflow_run'],head_repository_id=99)),
                   dict(workflow_run=dict(original['workflow_run'],head_sha=self.new_commit))]
        for change in mutations:
            with self.subTest(change=change):
                self.api.run_artifacts[100]=[dict(original,**change)]
                with self.assertRaises(ValueError):ev.fetch_source(self.api,self.old_commit)

    def test_incomplete_failed_reused_or_altered_original_results_are_rejected(self):
        original=copy.deepcopy(self.files)
        for case in ('missing_architecture','failed_junit','missing_package','wrong_snapshot','reused_core','missing_assertion','log_hash','core_count'):
            with self.subTest(case=case):
                self.files=copy.deepcopy(original)
                report=json.loads(self.files[self.report_key])
                if case=='missing_architecture':report['parallel']['verification'].pop()
                elif case=='failed_junit':self.files[report['ctest'][-1]['junit']]=b'<testsuite><testcase name="release.package"><skipped/></testcase></testsuite>'
                elif case=='missing_package':report['ctest'].pop()
                elif case=='wrong_snapshot':report['release']['snapshot_sha256']='0'*64
                else:
                    key=ev.report_key(report['parallel']['core_evidence'])+'/share/receipt.json'
                    receipt=json.loads(self.files[key])
                    if case=='reused_core':receipt['results'][0]['reused']=True
                    elif case=='log_hash':receipt['results'][0]['stdout_sha256']='0'*64
                    elif case=='core_count':receipt['results']=[]
                    else:
                        log=key.rsplit('/',1)[0]+'/'+receipt['results'][0]['stdout']
                        self.files[log]=b'test result: ok. 1 passed; 0 failed; 0 ignored;\n'
                        receipt['results'][0]['stdout_sha256']=ev.sha256(self.files[log])
                    self.files[key]=json.dumps(receipt).encode()
                self.files[self.report_key]=json.dumps(report).encode();self.repack()
                with self.assertRaises(ValueError):ev.fetch_source(self.api,self.old_commit)

    def test_version_normalization_preserves_all_other_product_and_policy_inputs(self):
        baseline=ev.remote_fingerprint(self.api,self.new_commit)
        files=copy.deepcopy(self.api.files[self.new_commit])
        for path,change in [('windows/src/engine.rs','new behavior'),('windows/Cargo.toml','\n[features]\nnew-feature=[]\n'),
                            ('windows/Cargo.lock','\n[[package]]\nname="dependency"\nversion="2"\n'),
                            ('CMakeLists.txt','\nadd_test(...)'),('scripts/test.ps1','\n# changed controller'),
                            ('scripts/release.py','\n# changed CI generator'),('UPSTREAM.json','new pin'),
                            ('MODEL-SOURCES.json','new model'),('RELEASE-CHANNEL.json','policy')]:
            with self.subTest(path=path):
                self.api.files[self.new_commit]=copy.deepcopy(files)
                if path=='RELEASE-CHANNEL.json':
                    channel=json.loads(files[path]);channel['build_linux']=True
                    self.api.files[self.new_commit][path]=json.dumps(channel)
                else:self.api.files[self.new_commit][path]=files.get(path,'')+change
                self.assertNotEqual(ev.remote_fingerprint(self.api,self.new_commit),baseline)
        self.api.files[self.new_commit]=copy.deepcopy(files)
        self.api.files[self.new_commit]['docs/releases/RELEASE-NOTES-0.16.1-beta.2.md']='approved notes'
        self.api.files[self.new_commit]['Changelog.md']='approved changelog'
        self.assertEqual(ev.remote_fingerprint(self.api,self.new_commit),baseline)
        for field,value in [('prerelease',False),('recommended_stable','0.16.1'),('unknown',True)]:
            self.api.files[self.new_commit]=copy.deepcopy(files)
            channel=json.loads(files['RELEASE-CHANNEL.json']);channel[field]=value
            self.api.files[self.new_commit]['RELEASE-CHANNEL.json']=json.dumps(channel)
            if field=='unknown':
                with self.assertRaises(ValueError):ev.remote_fingerprint(self.api,self.new_commit)
            else:self.assertNotEqual(ev.remote_fingerprint(self.api,self.new_commit),baseline)

    def test_changed_new_binary_source_or_test_inputs_require_full(self):
        bundle_root=self.root/'bundle';bundle_root.mkdir()
        (self.root/'RELEASE-CHANNEL.json').write_text('{"build_linux":false,"version":"0.16.1-beta.2"}')
        for field,value in [('files',{}),('source_key','changed'),('manifest_directory','other root'),('skip_arguments',[]),('toolchain','different MSVC/SDK'),('toolchain','')]:
            changed=dict(self.bundle,**{field:value})
            (bundle_root/'bundle.json').write_text(json.dumps(changed))
            with self.subTest(field=field),mock.patch.dict(os.environ,dict(GITHUB_EVENT_NAME='push',GITHUB_REF='refs/heads/main')),mock.patch.object(ev,'local_fingerprint',return_value=self.fp),mock.patch.object(ev.subprocess,'check_output',return_value=self.new_commit):
                with self.assertRaises(ValueError):ev.prepare(self.api,self.root,self.old_commit,bundle_root,self.root/'candidate')
        self.assertFalse((self.root/'candidate/source.json').exists())

    def test_environment_mismatch_and_unproven_timing_suites_execute(self):
        self.prepare()
        for environment in [dict(self.environment,ImageVersion='new image'),dict(self.environment,logical_processors=8),dict(self.environment,rustc='other rustc'),{}]:
            self.assertIsNone(ev.reuse_row(self.root/'snapshot','kn_tiny',environment,None))
        for name in ('engine_lm','engine_replay','engine_newword'):
            self.assertIsNone(ev.reuse_row(self.root/'snapshot',name,self.environment,None))
        for name in ('core','engine_cap'):
            self.assertIsNotNone(ev.reuse_row(self.root/'snapshot',name,self.environment,None))

    def test_single_core_executable_mismatch_only_removes_its_own_reuse(self):
        self.prepare()
        snapshot=self.root/'snapshot'
        before=ev.core_candidates(snapshot/'ci-reuse',self.new_bundle,self.environment)
        changed=copy.deepcopy(self.new_bundle)
        changed['files']['test/core/engine_cap.exe']='0'*64
        after=ev.core_candidates(snapshot/'ci-reuse',changed,self.environment)
        self.assertIn('engine_cap',before)
        self.assertEqual(set(after),set(before)-{'engine_cap'})
        changed['files']['test/data/fixture']='1'*64
        with self.assertRaisesRegex(ValueError,'input'):ev.core_candidates(snapshot/'ci-reuse',changed,self.environment)

    def test_timing_evidence_requires_cpu_load_memory_and_dedicated_runner(self):
        proven=dict(self.environment,timing_runner_class='dedicated-isolated')
        self.assertTrue(ci.environment_matches(proven,proven,timing=True))
        for changed in (dict(proven,cpu_name='different'),dict(proven,background_cpu_percent=50),
                        dict(proven,memory_available_bytes=1),dict(proven,timing_runner_class=None)):
            self.assertFalse(ci.environment_matches(proven,changed,timing=True))

    def test_manual_verify_linux_and_reused_baselines_cannot_authorize_reuse(self):
        with mock.patch.dict(os.environ,dict(GITHUB_EVENT_NAME='workflow_dispatch',GITHUB_REF='refs/heads/main')):
            with self.assertRaises(ValueError):ev.prepare(self.api,self.root,self.old_commit,self.root,self.root/'output')
        self.files[self.report_key]=json.dumps(dict(json.loads(self.files[self.report_key]),schema=5)).encode();self.repack()
        with self.assertRaises(ValueError):ev.fetch_source(self.api,self.old_commit)
        (self.root/'RELEASE-CHANNEL.json').write_text('{"build_linux":true}')
        with mock.patch.dict(os.environ,dict(GITHUB_EVENT_NAME='push',GITHUB_REF='refs/heads/main')):
            with self.assertRaisesRegex(ValueError,'Linux is no longer released'):ev.prepare(self.api,self.root,self.old_commit,self.root,self.root/'output')

class PartitionedReleaseTests(unittest.TestCase):
    """Exercise the schema 6 producer and consumer against isolated CTest-shaped data."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory(prefix='partitioned-release-')
        self.addCleanup(directory.cleanup)
        self.root = pathlib.Path(directory.name)
        self.snapshot = self.root / 'build/release-snapshots' / ('a' * 32)
        self.snapshot.mkdir(parents=True)
        self.evidence = self.root / 'build/reports/release-parallel-fixture'
        self.evidence.mkdir(parents=True)
        self.identity = dict(commit='1'*40,version='0.16.1-beta.2',snapshot_id=self.snapshot.name,
                             run_id='123',run_attempt='2',test_input_fingerprint='c'*64)
        self.bundle = dict(binaries=[dict(name=n, executable=f'test/{n}.exe', cases=['pass']) for n in ci.COSTS['core_seconds']],
                           files={f'test/{n}.exe': ev.sha256(n.encode()) for n in ci.COSTS['core_seconds']},
                           skip_arguments=['--skip','platform_exception'],commit=self.identity['commit'])
        x64 = [self.row(n, 'ci;fast;full') for n in ci.FAST]
        x64 += self.mixed_rows('full', 'x64')
        x64 += [self.row('full.dist-data','full;data', case='dist-data'),
                self.row('full.payload','full;fixture',FIXTURES_SETUP='RuntimePayload'),
                self.row('full.native.x64','full;tsf',FIXTURES_REQUIRED='RuntimePayload',RESOURCE_LOCK='model-runtime-0',
                         PROCESSORS=2, subcases=[dict(name='full.native.x64/keyboard1',parameters={'keyboard':1})]),
                self.row('full.cleanup','full;fixture',FIXTURES_CLEANUP='RuntimePayload'),
                self.row('full.core-suite','full;core'), self.row('release.package','release;package'),
                self.row('release.ui.verify','release;ui')]
        x86 = self.mixed_rows('release', 'x86')
        x86 += [self.row('release.windows-unit.x86','release;rust'),
               self.row('release.native.x86','release;tsf'), self.row('release.other.x86','release;tsf')]
        self.inventories = {'windows-x64':{'tests':x64},'windows-x86':{'tests':x86}}
        self.plan = ci.make_plan(self.inventories,self.identity,self.bundle)
        self.plan['validation_environment']={}
        self.put(self.snapshot/'ci-plan.json', self.plan)
        self.put(self.snapshot/'core-tests/bundle.json',self.bundle)
        self.bundle_hash=ev.sha256((self.snapshot/'core-tests/bundle.json').read_bytes())
        self.put(self.snapshot/'snapshot.json',dict(schema=1,id=self.snapshot.name,
                 source=dict(commit=self.identity['commit'],version=self.identity['version'],clean=True),
                 files={'payload/data/model':'a'*64,'payload/profiles/windows.ini':'b'*64,
                        'core-tests/bundle.json':self.bundle_hash,
                        'ci-plan.json':ev.sha256((self.snapshot/'ci-plan.json').read_bytes()),
                        **{'core-tests/'+p:h for p,h in self.bundle['files'].items()}}))
        self.snapshot_hash=ev.sha256((self.snapshot/'snapshot.json').read_bytes())

    @staticmethod
    def row(name,labels,case='fixture',subcases=None,**properties):
        return dict(name=name,command=['pwsh.exe','-File','ctest-case.ps1','-CaseId',case,'-TestName',name],
                    properties=[dict(name=k,value=v) for k,v in dict(properties,LABELS=labels).items()],
                    subcases=subcases or [])

    def mixed_rows(self, level, arch):
        setup, *cases = ci.mixed_regressions(level, arch)
        return [self.row(setup, f'{level};rust', case='mixed-regression',
                         FIXTURES_SETUP='MixedRegressionBinary', TIMEOUT=900),
                *(self.row(n, f'{level};rust', case='mixed-regression',
                           FIXTURES_REQUIRED='MixedRegressionBinary', TIMEOUT=300) for n in cases)]

    def test_partition_keeps_mixed_regression_cases_and_their_deadlines(self):
        for level, arch in (('full', 'x64'), ('release', 'x86')):
            expected=set(ci.mixed_regressions(level, arch))
            owner=next(p for p in self.plan['native'] if expected.intersection(p['tests']))
            self.assertEqual(arch, owner['architecture'])
            self.assertTrue(expected.issubset(owner['tests']))
            self.assertTrue(expected.issubset(ci.fixture_closure(self.plan, owner)))
            preset=f'windows-{arch}'
            changed=copy.deepcopy(self.inventories[preset])
            row=next(r for r in changed['tests'] if r['name'] in expected and '.compile.' not in r['name'])
            next(p for p in row['properties'] if p['name']=='TIMEOUT')['value']=301
            with self.assertRaisesRegex(ValueError, 'timeout'):
                ci.actual_inventory_matches(self.plan, preset, changed)
            missing=copy.deepcopy(self.inventories)
            missing[preset]['tests']=[r for r in missing[preset]['tests'] if r['name']!=row['name']]
            with self.assertRaisesRegex(ValueError, 'mandatory'):
                ci.make_plan(missing,self.identity,self.bundle)

    @staticmethod
    def put(path,value):
        path.parent.mkdir(parents=True,exist_ok=True)
        path.write_text(json.dumps(value),encoding='utf-8')

    def write_evidence(self, reused=None, environment=None):
        reused=reused or {}
        for part in self.plan['native']:
            folder=self.evidence/('verify-'+part['id'])
            folder.mkdir()
            preset='windows-'+part['architecture']
            names=ci.fixture_closure(self.plan,part)
            reused_here={name:reused[name] for name in names if name in reused}
            self.put(folder/'ci-selection.json',{'reused':reused_here})
            self.put(folder/'ci-environment.json',environment or {})
            junit=folder/'junit.xml'
            log=folder/'ctest.log'
            junit.write_text('<testsuite>'+''.join(f'<testcase name="{n}" status="run"/>' for n in names if n not in reused_here)+'</testsuite>')
            log.write_text('actual fixture run')
            subcases=[dict(sub,preset=preset,parent=row['name'],selected=True,status='passed',attempts=[dict(status='passed')])
                      for row in self.plan['rows'] if row['preset']==preset and row['name'] in names for sub in row['subcases']]
            report=dict(schema=6,status='passed',commit=self.identity['commit'],release_verify=True,ci_safe=True,subcases=subcases,
                        results=[dict(name=n,preset=preset,status='passed',
                                      source=reused_here.get(n),
                                      attempts=[] if n in reused_here else [dict(log=str(log),junit=str(junit),status='passed')]) for n in names],
                        selection=dict(selected=[dict(name=n,preset=preset) for n in names],not_selected=[]),
                        ctest=[dict(preset=preset,junit=str(junit),log=str(log),snapshot_id=self.snapshot.name,snapshot_sha256=self.snapshot_hash)])
            self.put(folder/'report.json',report)
            ci.collect_group(self.root,self.snapshot,folder,part['id'],self.snapshot_hash)
            receipt=dict(schema=6,architecture=part['architecture'],partition=part['id'],status='passed',
                         run_id=self.identity['run_id'],run_attempt=self.identity['run_attempt'],
                         version=self.identity['version'],commit=self.identity['commit'],root=str(folder),
                         snapshot_id=self.snapshot.name,snapshot_sha256=self.snapshot_hash,
                         files={p.relative_to(folder).as_posix():ev.sha256(p.read_bytes()) for p in folder.rglob('*') if p.is_file()})
            self.put(folder/'evidence.json',receipt)
        for part in self.plan['core']:
            folder=self.evidence/'core'/part['id']
            folder.mkdir(parents=True)
            results=[]
            for name in part['tests']:
                stdout=f'{name}.txt'
                stderr=f'{name}.err'
                log=b'test pass ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n'
                (folder/stdout).write_bytes(log)
                (folder/stderr).write_bytes(b'')
                threads=1 if name in ci.LATENCY_ORDER else 4
                results.append(dict(name=name, status='passed', executed=True, reused=False, evidence_mode='executed',
                                    processes=1, exit_code=0, threads=threads, duration_seconds=1.0,
                                    arguments=self.bundle['skip_arguments']+[f'--test-threads={threads}'],
                                    executable_sha256=self.bundle['files'][f'test/{name}.exe'],
                                    stdout=stdout,stderr=stderr,stdout_sha256=ev.sha256(log),stderr_sha256=ev.sha256(b'')))
            self.put(folder/'receipt.json',dict(schema=6,shard=part['id'],status='passed',commit=self.identity['commit'],
                     run_id=self.identity['run_id'],run_attempt=self.identity['run_attempt'],snapshot_id=self.snapshot.name,
                     snapshot_sha256=self.snapshot_hash,bundle_sha256=self.bundle_hash,results=results,environment={}))
        (self.evidence/'junit-core-shards.xml').write_text('<testsuite><testcase name="full.core-suite" status="run"/></testsuite>')
        (self.evidence/'ctest-core-shards.log').write_text('validated complete Core fixture')
        return ci.aggregate(self.root,self.snapshot,self.evidence,self.snapshot_hash)

    def verify(self,report):
        return ci.validate_coverage(self.plan,report,lambda p:ci.read_local(self.root,p),self.bundle,
                                    self.snapshot_hash,self.bundle_hash,before_package=True)

    def test_full_fallback_partitions_exact_coverage_and_keeps_local_fixture_and_latency_order(self):
        self.assertEqual(len(self.plan['core']),6)
        planned = [n for p in self.plan['core'] for n in p['tests']]
        self.assertEqual(len(planned),41)
        self.assertEqual(planned.count('word_boost'),1)
        holders=[p for p in self.plan['core'] if set(ci.LATENCY_ORDER)&set(p['tests'])]
        self.assertEqual([p['tests'] for p in holders],[list(ci.LATENCY_ORDER)])
        part=next(p for p in self.plan['native'] if 'full.native.x64' in p['tests'])
        self.assertTrue({'full.payload','full.cleanup','full.native.x64'}<=set(ci.fixture_closure(self.plan,part)))
        self.assertEqual(len([p for p in self.plan['matrix'] if p['phase']=='Verify']),6)
        report=self.write_evidence()
        native,core=self.verify(report)
        self.assertEqual(len(core),41)
        self.assertTrue(core['word_boost']['executed'])
        self.assertEqual(len(report['subcases']),1)
        self.assertIn('windows-x64::fast.infrastructure',native)
        self.assertNotIn('windows-x64::release.ui.verify',native)
        self.assertEqual(report['evidence_mode'],'executed')

    def test_core_plan_requires_word_boost_even_if_the_count_is_complete(self):
        bundle=copy.deepcopy(self.bundle)
        word_boost=next(b for b in bundle['binaries'] if b['name']=='word_boost')
        word_boost['name']='unexpected_suite'
        with self.assertRaisesRegex(ValueError,'including word_boost'):
            ci.make_plan(self.inventories,self.identity,bundle)

    def test_aggregate_refuses_missing_duplicate_wrong_snapshot_attempt_and_changed_log(self):
        report=self.write_evidence()
        self.verify(report)
        for defect in ('missing','duplicate','wrong_attempt','wrong_snapshot','missing_subcase','forged_core_mode'):
            bad=copy.deepcopy(report)
            if defect=='missing':bad['ci']['groups'].pop()
            if defect=='duplicate':bad['ci']['groups'][-1]=bad['ci']['groups'][0]
            if defect=='wrong_attempt':bad['ci']['groups'][1]['run_attempt']='1'
            if defect=='wrong_snapshot':bad['ci']['groups'][1]['snapshot_sha256']='0'*64
            if defect=='missing_subcase':bad['subcases']=[]
            if defect=='forged_core_mode':bad['results'][-1]['evidence_mode']='reused'
            with self.subTest(defect=defect),self.assertRaises(ValueError):self.verify(bad)
        (self.evidence/'verify-x86-1/ctest.log').write_text('changed after receipt')
        with self.assertRaisesRegex(ValueError,'evidence file changed'):self.verify(report)

    def test_reuse_keeps_binary_partition_nonempty_and_never_schedules_an_empty_job(self):
        names={b['name'] for b in self.bundle['binaries']}
        plans=ci.make_plan(self.inventories,self.identity,self.bundle,{n:{'evidence_mode':'reused'} for n in names-ci.TIMING_CORE})
        self.assertEqual(len(names-ci.TIMING_CORE),33)
        self.assertCountEqual([n for p in plans['core'] for n in p['tests']],ci.TIMING_CORE)
        self.assertLess(len(plans['core']),6)
        plans=ci.make_plan(self.inventories,self.identity,self.bundle,{n:{'evidence_mode':'reused'} for n in names})
        self.assertEqual(plans['core'],[])
        self.assertEqual(len(plans['matrix']),6)

    def test_native_static_data_reuse_has_original_receipt_and_no_current_junit(self):
        environment=dict(ImageOS='win2025',ImageVersion='fixture',os='fixture',machine='AMD64',workspace=str(self.root),
                         rustc='rustc',cargo='cargo',cmake='cmake',pwsh='pwsh',
                         native_toolchain='native',logical_processors=4,system_dlls={'ntdll.dll':'a'*64},
                         pwsh_sha256='b'*64,git_sha256='c'*64)
        row=next(row for row in self.plan['rows'] if row['name']=='full.dist-data')
        bindings=ci.make_bindings(self.root,self.snapshot,self.plan,row,environment,ci.declared_invocation(row))
        name='build/reports/original/ci-data.json'
        original=dict(bindings=bindings,environment=environment,evidence_mode='executed')
        source=dict(origin=dict(run_id=100,run_attempt=1,commit='6'*40,snapshot_id='a'*32,
                                snapshot_sha256='b'*64,artifact_digest='sha256:'+'d'*64,
                                test_input_fingerprint=self.identity['test_input_fingerprint']),
                    report=dict(ci=dict(case_evidence={ci.key(row):dict(original,receipt_file=name)})),
                    files={name:json.dumps(original).encode()})
        proof=ci.reuse_case(row,bindings,environment,source)
        self.assertIsNotNone(proof)
        self.assertIsNone(ci.reuse_case(row,dict(bindings,dependency_sha256='0'*64),environment,source))
        self.assertIsNone(ci.reuse_case(row,bindings,dict(environment,ImageVersion='different'),source))
        version_sensitive=next(r for r in self.plan['rows'] if r['name']=='release.windows-unit.x86')
        self.assertIsNone(ci.reuse_case(version_sensitive,bindings,environment,source))
        report=self.write_evidence({row['name']:proof},environment)
        bind=lambda r,e:ci.make_bindings(self.root,self.snapshot,self.plan,r,e,ci.declared_invocation(r))
        cases,_=ci.validate_coverage(self.plan,report,lambda p:ci.read_local(self.root,p),self.bundle,
                   self.snapshot_hash,self.bundle_hash,source,before_package=True,bind_current=bind)
        self.assertEqual(cases[ci.key(row)]['evidence_mode'],'reused')
        self.assertEqual(cases[ci.key(row)]['logs'],{})
        with self.assertRaisesRegex(ValueError,'current sealed inputs'):
            ci.validate_coverage(self.plan,report,lambda p:ci.read_local(self.root,p),self.bundle,
                   self.snapshot_hash,self.bundle_hash,source,before_package=True,bind_current=lambda r,e:{})

    def test_schema_six_attests_full_release_after_packaging_and_uses_dynamic_job_list(self):
        report=self.write_evidence()
        permit=self.evidence/'packaging-permit.json'
        self.put(permit,report)
        junit=self.evidence/'junit-package.xml'
        junit.write_text('<testsuite><testcase name="release.package" status="run"/></testsuite>')
        report['status']='passed'
        report['release']['packaging_permit']=str(permit)
        report['selection']['selected'].append(dict(preset='windows-x64',name='release.package'))
        report['results'].append(dict(preset='windows-x64',name='release.package',status='passed',evidence_mode='executed'))
        report['ctest'].append(dict(preset='windows-x64',junit=str(junit),snapshot_id=self.snapshot.name,snapshot_sha256=self.snapshot_hash))
        report_path=self.evidence/'report.json'
        self.put(report_path,report)
        files={p.relative_to(self.root).as_posix():p.read_bytes() for p in self.evidence.rglob('*') if p.is_file()}
        files.update({'source-plan.json':(self.snapshot/'ci-plan.json').read_bytes(),
                      'source-bundle.json':(self.snapshot/'core-tests/bundle.json').read_bytes(),
                      'source-snapshot.json':(self.snapshot/'snapshot.json').read_bytes()})
        att=dict(schema=2,scope='complete-ci-safe-release',evidence_mode='executed',
                 version=self.identity['version'],commit=self.identity['commit'],run_id=123,run_attempt=2,
                 snapshot_id=self.snapshot.name,snapshot_sha256=self.snapshot_hash,
                 required_jobs=ci.required_jobs(self.plan),report=report_path.relative_to(self.root).as_posix())
        att['files']={p:ev.sha256(data) for p,data in files.items()}
        buffer=io.BytesIO()
        with zipfile.ZipFile(buffer,'w',zipfile.ZIP_DEFLATED) as archive:
            for path,data in files.items():archive.writestr(path,data)
            archive.writestr('attestation.json',json.dumps(att))
        restored=ev.validate_archive(buffer.getvalue())
        self.assertEqual(len(restored[2]),41)
        self.assertTrue(restored[2]['word_boost'][0]['executed'])
        self.assertIn('Windows Release / CTest x86 3',restored[0]['required_jobs'])

if __name__ == '__main__':
    unittest.main()
