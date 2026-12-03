"""Build artifacts first; resume only a same-source draft and publish after every asset verifies."""
from __future__ import annotations
import argparse, base64, hashlib, json, os, pathlib, re, tomllib, urllib.error, urllib.parse, urllib.request
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parents[1]
VERSION_RE = re.compile(r'\d+\.\d+\.\d+(?:-beta\.\d+)?')
STABLE_VERSION_RE = re.compile(r'\d+\.\d+\.\d+')
SHA_RE = re.compile(r'[0-9a-f]{40}')
ZERO_SHA = '0' * 40
REPO_RE = re.compile(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+')
RELEASE_CHANNEL_KEYS = frozenset({'version', 'prerelease', 'recommended_stable', 'build_linux'})

class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

def filehash(path):
    with pathlib.Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

class GitHub:
    def __init__(self, repository, token):
        if not REPO_RE.fullmatch(repository):
            raise ValueError('Invalid repository')
        self.repository = repository
        self.base = f'https://api.github.com/repos/{repository}'
        self.token = token

    def request(self, method, path, body=None):
        raw = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.base + path, data=raw, method=method, headers={
            'User-Agent': 'Shanjie-Release', 'Accept': 'application/vnd.github+json',
            'Authorization': 'Bearer ' + self.token, 'Content-Type': 'application/json',
            'X-GitHub-Api-Version': '2022-11-28'})
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            if method == 'GET' and error.code == 404:
                return None
            raise

    def upload(self, release, path):
        # Never trust an upload URL supplied by release metadata to receive the token.
        repository = self.base.removeprefix('https://api.github.com/repos/')
        url = f'https://uploads.github.com/repos/{repository}/releases/{release["id"]}/assets?'
        url += urllib.parse.urlencode({'name': path.name})
        with path.open('rb') as stream:
            request = urllib.request.Request(url, data=stream, method='POST', headers={
                'User-Agent': 'Shanjie-Release', 'Authorization': 'Bearer ' + self.token,
                'Content-Type': 'application/octet-stream', 'Content-Length': str(path.stat().st_size)})
            with urllib.request.urlopen(request, timeout=300) as response:
                return json.load(response)

    def download_artifact(self, artifact_id, max_bytes=1024 * 1024):
        if type(artifact_id) is not int or artifact_id <= 0:
            raise ValueError('Invalid artifact ID')
        # Never send the GitHub token to an untrusted or redirected storage URL.
        url = f'{self.base}/actions/artifacts/{artifact_id}/zip'
        request = urllib.request.Request(url, method='GET', headers={
            'User-Agent': 'Shanjie-Release', 'Accept': 'application/vnd.github+json',
            'Authorization': 'Bearer ' + self.token, 'X-GitHub-Api-Version': '2022-11-28'})
        opener = urllib.request.build_opener(_NoRedirectHandler())
        redirect_url = None
        try:
            with opener.open(request, timeout=60) as response:
                data = response.read(max_bytes + 1)
                if len(data) > max_bytes:
                    raise ValueError('Artifact exceeds size limit')
                return data
        except urllib.error.HTTPError as error:
            try:
                if error.code in (404, 410):
                    return None
                if error.code in (301, 302, 303, 307, 308):
                    redirect_url = error.headers.get('Location')
                    if not redirect_url or not redirect_url.startswith('https://'):
                        raise ValueError('Artifact redirect URL is missing or non-HTTPS') from error
                else:
                    raise
            finally:
                error.close()
        download = urllib.request.Request(redirect_url, method='GET', headers={'User-Agent': 'Shanjie-Release'})
        try:
            with urllib.request.urlopen(download, timeout=60) as response:
                data = response.read(max_bytes + 1)
                if len(data) > max_bytes:
                    raise ValueError('Artifact exceeds size limit')
                return data
        except urllib.error.HTTPError as error:
            try:
                if error.code in (404, 410):
                    return None
                raise
            finally:
                error.close()

def validate_release_channel(channel, context='current commit'):
    if not isinstance(channel, dict):
        raise ValueError(f'release_channel_policy_conflict: invalid RELEASE-CHANNEL.json object in {context}')
    unknown_keys = sorted(set(channel) - RELEASE_CHANNEL_KEYS)
    if unknown_keys:
        raise ValueError(
            f'release_channel_policy_conflict: unknown RELEASE-CHANNEL.json field(s) in {context}: '
            f'{", ".join(unknown_keys)}; update release policy handling or bump to a new version before releasing'
        )
    missing_keys = sorted(RELEASE_CHANNEL_KEYS - set(channel))
    if missing_keys:
        raise ValueError(
            f'release_channel_policy_conflict: RELEASE-CHANNEL.json in {context} is missing required field(s): '
            f'{", ".join(missing_keys)}'
        )
    version = channel.get('version')
    if type(version) is not str or not VERSION_RE.fullmatch(version):
        raise ValueError('Invalid release version')
    if type(channel.get('prerelease')) is not bool or type(channel.get('build_linux')) is not bool:
        raise ValueError('Release channel does not match the source version')
    if channel['build_linux']:
        # Kept as a fixed field so channel policy still compares across commits.
        raise ValueError(f'release_channel_policy_conflict: Linux is no longer released; build_linux must be false ({context})')
    recommended_stable = channel.get('recommended_stable')
    if type(recommended_stable) is not str or not STABLE_VERSION_RE.fullmatch(recommended_stable):
        raise ValueError(
            f'release_channel_policy_conflict: invalid recommended_stable in RELEASE-CHANNEL.json ({context})'
        )
    if channel['prerelease'] != ('-beta.' in version):
        raise ValueError(
            'release_channel_policy_conflict: RELEASE-CHANNEL.json prerelease does not match the version suffix; '
            'bump to a new version or use gh release edit for an already published release'
        )
    return dict(channel)

def parse_release_version(channel_text, cargo_text, lock_text, csproj_text):
    channel = json.loads(channel_text)
    channel = validate_release_channel(channel)
    cargo = tomllib.loads(cargo_text)
    cargo_version = cargo.get('package', {}).get('version')
    lock = tomllib.loads(lock_text)
    lock_versions = [pkg.get('version') for pkg in lock.get('package', []) if pkg.get('name') == 'shanjie-windows']
    if len(lock_versions) != 1:
        raise ValueError('Cargo.lock must contain one shanjie-windows package')
    ui_root = ET.fromstring(csproj_text)
    ui_versions = [el.text.strip() for el in ui_root.findall('./PropertyGroup/Version') if el.text and el.text.strip()]
    if len(ui_versions) != 1:
        raise ValueError('Shanjie.UI.csproj must contain one Version element')
    version = channel['version']
    if cargo_version != version or lock_versions[0] != version or ui_versions[0] != version:
        raise ValueError('Release versions in Cargo, Cargo.lock, WinUI and RELEASE-CHANNEL.json must match')
    return channel

def configuration(root, sha):
    if not SHA_RE.fullmatch(sha):
        raise ValueError('A full source commit is required')
    channel = parse_release_version(
        (root / 'RELEASE-CHANNEL.json').read_text(encoding='utf-8-sig'),
        (root / 'windows/Cargo.toml').read_text(encoding='utf-8-sig'),
        (root / 'windows/Cargo.lock').read_text(encoding='utf-8-sig'),
        (root / 'ui/Shanjie.UI.csproj').read_text(encoding='utf-8-sig'),
    )
    version = channel['version']
    notes = root / f'docs/releases/RELEASE-NOTES-{version}.md'
    return channel | {'channel': dict(channel), 'tag': 'v' + version, 'sha': sha, 'notes': notes.read_text(encoding='utf-8-sig')}

def read_remote_file(api, sha, path):
    raw = read_remote_blob_bytes(api, sha, path)
    if raw is None:
        raise ValueError(f'before_commit_unavailable: unable to read {path} at commit {sha}')
    try:
        return raw.decode('utf-8-sig')
    except UnicodeDecodeError as error:
        raise ValueError(f'before_commit_unavailable: invalid content for {path} at commit {sha}') from error

def read_remote_blob_bytes(api, sha, path):
    encoded_path = urllib.parse.quote(path, safe='/')
    item = api.request('GET', f'/contents/{encoded_path}?ref={sha}')
    if (not isinstance(item, dict) or item.get('type') != 'file'
            or item.get('encoding') != 'base64' or not isinstance(item.get('content'), str)):
        return None
    try:
        return base64.b64decode(item['content'])
    except ValueError:
        return None

def read_before_channel(api, before):
    if not before or not SHA_RE.fullmatch(before) or before == ZERO_SHA:
        raise ValueError('before_commit_unavailable: push event requires a valid non-zero before commit SHA')
    channel_text = read_remote_file(api, before, 'RELEASE-CHANNEL.json')
    cargo_text = read_remote_file(api, before, 'windows/Cargo.toml')
    lock_text = read_remote_file(api, before, 'windows/Cargo.lock')
    csproj_text = read_remote_file(api, before, 'ui/Shanjie.UI.csproj')
    try:
        return parse_release_version(channel_text, cargo_text, lock_text, csproj_text)
    except (ValueError, ET.ParseError) as error:
        if str(error).startswith('release_channel_policy_conflict:'):
            raise ValueError(
                f'release_channel_policy_conflict: before commit {before} has invalid RELEASE-CHANNEL.json policy: {error}'
            ) from error
        raise ValueError(f'before_commit_unavailable: invalid version metadata at commit {before}: {error}') from error

def read_before_version(api, before):
    return read_before_channel(api, before)['version']

def channel_policy_from_config(config):
    raw = config['channel'] if 'channel' in config else {
        key: value for key, value in config.items() if key not in ('tag', 'sha', 'notes')
    }
    return validate_release_channel(raw, context='current commit')

def compare_release_channel_policy(before_channel, current_channel, tag):
    validated_current = validate_release_channel(current_channel, context='current commit')
    validated_before = validate_release_channel(before_channel, context='before commit')
    changed = sorted(
        key for key in (set(validated_before) | set(validated_current))
        if key != 'version' and (
            key not in validated_before
            or key not in validated_current
            or type(validated_before[key]) is not type(validated_current[key])
            or validated_before[key] != validated_current[key]
        )
    )
    if changed:
        raise ValueError(
            f'release_channel_policy_conflict: RELEASE-CHANNEL.json non-version policy changed '
            f'({", ".join(changed)}) while version stayed at already published release {tag}; '
            'published releases cannot be updated in place — bump to a new version or handle channel policy '
            'separately (for example with gh release edit)'
        )

def marker(config):
    return f'<!-- shanjie-release-source:{config["sha"]} -->'

def existing(api, config):
    tag = urllib.parse.quote(config['tag'], safe='')
    release = api.request('GET', '/releases/tags/' + tag)
    if release and not release['draft']:
        return release  # Published releases are immutable, even after a complete rerun.
    # The tag lookup never returns drafts (a draft has no tag yet), so find them in the list.
    drafts = []
    for page in range(1, 11):
        items = api.request('GET', f'/releases?per_page=100&page={page}') or []
        drafts += [r for r in items if r.get('draft') and r.get('tag_name') == config['tag']]
        if len(items) < 100:
            break
    else:
        raise ValueError('Too many releases to search for a draft')
    if len(drafts) > 1:
        raise ValueError('Several drafts share this tag; review them before publishing: '
                         + ', '.join(str(d.get('id')) for d in drafts))
    release = drafts[0] if drafts else None
    ref = api.request('GET', '/git/ref/tags/' + tag)
    if ref:
        obj = ref['object']
        for _ in range(5):
            if obj['type'] != 'tag':
                break
            obj = api.request('GET', '/git/tags/' + obj['sha'])['object']
        if obj['type'] != 'commit' or obj['sha'] != config['sha']:
            raise ValueError('version_tag_conflict: Tag belongs to another source commit')
        if not release:
            raise ValueError('version_tag_conflict: Tag exists without a release; review it before publishing')
    if release and (marker(config) not in (release.get('body') or '')
                    or release.get('target_commitish') != config['sha']
                    or release.get('tag_name') != config['tag']):
        raise ValueError('Draft source is missing or differs; refusing to modify it')
    return release

def plan_release(api, config, verify=False, event_name='workflow_dispatch', before=None, target_branch='main'):
    if verify:
        return {'run_release': True, 'run_full_tests': True, 'publish': False, 'reason': 'verify_requested'}
    import release_evidence as evidence
    if event_name not in ('push', 'workflow_dispatch'):
        raise ValueError(f'Unsupported release plan event: {event_name!r}')
    if event_name == 'push' and before and not SHA_RE.fullmatch(before):
        raise ValueError(f'before_commit_unavailable: invalid before commit SHA {before!r}')
    current_channel = channel_policy_from_config(config)
    try:
        release = existing(api, config)
    except ValueError as error:
        # Every main push reaches Plan. A draft left by another commit must stay
        # untouched, but it must not turn unrelated pushes red: verify without publishing.
        if event_name != 'push' or not str(error).startswith('Draft source is missing or differs'):
            raise
        return {'run_release': True, 'run_full_tests': True, 'publish': False,
                'reason': 'draft_source_differs_release_unpublished', 'detail': str(error)}
    if release and not release['draft']:
        if event_name == 'push':
            before_channel = read_before_channel(api, before)
            before_version = before_channel['version']
            if before_version != config['version']:
                raise ValueError(
                    f'version_tag_conflict: version changed from {before_version} to {config["version"]}, '
                    f'but published release {config["tag"]} already exists'
                )
            compare_release_channel_policy(before_channel, current_channel, config['tag'])
            # PR CI and local FULL/RELEASE cover ordinary merges. Only a new
            # version builds, runs RELEASE acceptance and publishes on Actions.
            return {
                'run_release': False,
                'run_full_tests': False,
                'publish': False,
                'reason': 'existing_published_tag_no_release_needed',
                'before_version': before_version,
            }
        return {
            'run_release': False,
            'run_full_tests': False,
            'publish': False,
            'reason': 'existing_published_tag_no_release_needed',
        }
    if release and release['draft']:
        return {'run_release': True, 'run_full_tests': True, 'publish': True, 'reason': 'draft_release_resume_required'}
    # Until the new binaries and actual runner are available, Full is mandatory.
    # A pure-version main push may subsequently prove a narrow Core reuse scope.
    result = {'run_release': True, 'run_full_tests': True, 'publish': True, 'reason': 'new_release_required'}
    if event_name == 'push':
        try:
            before_channel = read_before_channel(api, before)
        except ValueError as error:
            # The before commit only decides optional Core reuse; keep the Full release.
            before_channel = None
            result['reuse_detail'] = str(error)
        pulls = api.request('GET', f'/commits/{config["sha"]}/pulls?per_page=100')
        merged = [pr for pr in pulls if isinstance(pr, dict) and pr.get('merged_at')
                  and pr.get('merge_commit_sha') == config['sha'] and pr.get('base', {}).get('ref') == 'main'] if isinstance(pulls, list) else []
        if target_branch != 'main' or len(merged) != 1:
            result.update(publish=False, reason='unverified_main_push_full_release')
        elif before_channel and before_channel['version'] != config['version']:
            result['reuse_source_commit'] = before
    return result

def plan(api, config, verify, event_name='workflow_dispatch', before=None, target_branch='main'):
    return plan_release(
        api, config, verify=verify, event_name=event_name, before=before, target_branch=target_branch
    )['publish']

# Builds from before the rename look for this name when they check for updates; the same installer is
# also published under it, with its own checksum file, until those builds have updated.
LEGACY_PACKAGE = 'Shanjie-Windows-Setup.exe'

def manifest(config, platform, folder):
    pattern = 'Featherkey-Windows-Setup.exe'
    packages = list(folder.glob(pattern))
    if len(packages) != 1:
        raise ValueError('Expected one installer/package')
    package = packages[0]
    checksum = package.with_name(package.name + '.sha256')
    if checksum.read_text(encoding='utf-8-sig').strip() != f'{filehash(package)}  {package.name}':
        raise ValueError('Package checksum does not match')
    legacy = package.with_name(LEGACY_PACKAGE)
    legacy.write_bytes(package.read_bytes())
    legacy_checksum = legacy.with_name(LEGACY_PACKAGE + '.sha256')
    legacy_checksum.write_text(f'{filehash(legacy)}  {LEGACY_PACKAGE}\n', encoding='utf-8')
    data = {'sha': config['sha'], 'tag': config['tag'], 'platform': platform,
            'assets': [{'name': p.name, 'size': p.stat().st_size, 'sha256': filehash(p)}
                       for p in [package, checksum, legacy, legacy_checksum]]}
    (folder / 'release-source.json').write_text(json.dumps(data, indent=2) + '\n', encoding='utf-8')

def assets_for(config, folder, platform=None):
    files = {}
    platforms = set()
    for path in folder.rglob('release-source.json'):
        data = json.loads(path.read_text(encoding='utf-8'))
        if data['sha'] != config['sha'] or data['tag'] != config['tag'] or data['platform'] in platforms:
            raise ValueError('Artifact source, version or platform differs')
        platforms.add(data['platform'])
        if len(data['assets']) != 4:
            raise ValueError('Artifact must contain package and checksum under the current and legacy names')
        for asset in data['assets']:
            name = asset['name']
            if name in files or pathlib.Path(name).name != name or '/' in name or '\\' in name:
                raise ValueError('Invalid or duplicate asset name')
            source = path.parent / name
            if not source.is_file() or source.is_symlink() or source.stat().st_size != asset['size'] or filehash(source) != asset['sha256']:
                raise ValueError('Artifact content differs from its manifest')
            files[name] = (source, asset)
        # Recheck the relationship, not just two independently valid hashes.
        pattern = 'Featherkey-Windows-Setup.exe'
        packages = list(path.parent.glob(pattern))
        names = {packages[0].name, packages[0].name + '.sha256', LEGACY_PACKAGE, LEGACY_PACKAGE + '.sha256'} if len(packages) == 1 else set()
        if not names or set(a['name'] for a in data['assets']) != names:
            raise ValueError('Unexpected release asset names')
        for package in [packages[0], path.parent / LEGACY_PACKAGE]:
            checksum = package.with_name(package.name + '.sha256')
            if checksum.read_text(encoding='utf-8-sig').strip() != f'{filehash(package)}  {package.name}':
                raise ValueError('Artifact checksum does not match its package')
        if filehash(path.parent / LEGACY_PACKAGE) != filehash(packages[0]):
            raise ValueError('Legacy-named installer differs from the package')
    expected = {platform} if platform else {'windows'}
    if platforms != expected:
        raise ValueError('Missing or unexpected platform artifacts')
    return files

def check_remote(remote, expected):
    if remote.get('state') != 'uploaded' or remote.get('size') != expected['size'] or remote.get('digest') != 'sha256:' + expected['sha256']:
        raise ValueError('Existing/uploaded asset content differs or has no verifiable digest')

def publish(api, config, folder):
    files = assets_for(config, folder)  # No remote mutation before all local artifacts verify.
    release = existing(api, config)
    if release and not release['draft']:
        print('Release already public; no changes')
        return
    if not release:
        release = api.request('POST', '/releases', {
            'tag_name': config['tag'], 'target_commitish': config['sha'],
            'name': '輕羽注音 ' + config['version'], 'body': config['notes'] + '\n\n' + marker(config),
            'draft': True, 'prerelease': config['prerelease'], 'make_latest': 'false'})
    route = f'/releases/{release["id"]}'
    def remote_assets():
        items = api.request('GET', route + '/assets?per_page=100')
        if len(items) != len({a['name'] for a in items}) or any(a['name'] not in files for a in items):
            raise ValueError('Draft has duplicate or unexpected assets; manual review required')
        return {a['name']: a for a in items}
    present = remote_assets()
    # Check every preexisting asset before uploading any missing one.
    for name, remote in present.items():
        check_remote(remote, files[name][1])
    for name, (path, expected) in files.items():
        if name not in present:
            check_remote(api.upload(release, path), expected)
    present = remote_assets()
    if present.keys() != files.keys():
        raise ValueError('Draft is incomplete')
    for name, remote in present.items():
        check_remote(remote, files[name][1])
    # Recheck source/visibility just before the single publication mutation.
    current = existing(api, config)
    if not current or not current['draft'] or current['id'] != release['id']:
        raise ValueError('Release state changed during upload')
    api.request('PATCH', route, {'draft': False, 'prerelease': config['prerelease'],
                               'make_latest': 'false' if config['prerelease'] else 'true'})

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['plan', 'manifest', 'check', 'publish'])
    parser.add_argument('--root', type=pathlib.Path, default=ROOT)
    parser.add_argument('--folder', type=pathlib.Path)
    parser.add_argument('--platform', choices=['windows'])
    parser.add_argument('--verify', action='store_true')
    parser.add_argument('--event-name', default=os.environ.get('GITHUB_EVENT_NAME', ''))
    parser.add_argument('--before', default='')
    parser.add_argument('--branch', default=os.environ.get('GITHUB_REF_NAME') or 'main')
    args = parser.parse_args()
    config = configuration(args.root, os.environ.get('GITHUB_SHA', ''))
    if args.mode == 'manifest':
        manifest(config, args.platform, args.folder)
        return
    if args.mode == 'check':
        files = assets_for(config, args.folder, args.platform)
        print(f'Verified {len(files)} release assets from {args.platform or "the required platforms"}')
        return
    if args.mode == 'plan':
        api = None if args.verify else GitHub(os.environ['GITHUB_REPOSITORY'], os.environ['GH_TOKEN'])
        decision = plan_release(
            api, config, verify=args.verify, event_name=args.event_name,
            before=args.before, target_branch=args.branch,
        )
        outputs = {
            'tag': config['tag'],
            'run_release': decision['run_release'],
            'run_full_tests': decision['run_full_tests'],
            'reuse_source_commit': decision.get('reuse_source_commit', ''),
            'publish': decision['publish'],
            'reason': decision['reason'],
        }
        summary = (f"Release plan: tag={outputs['tag']} run_release={str(outputs['run_release']).lower()} "
                   f"run_full_tests={str(outputs['run_full_tests']).lower()} publish={str(outputs['publish']).lower()} reason={outputs['reason']}")
        if 'before_version' in decision:
            summary += f" before_version={decision['before_version']}"
        print(summary)
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as stream:
            for key, value in outputs.items():
                print(f'{key}={str(value).lower() if isinstance(value, bool) else value}', file=stream)
    else:
        api = GitHub(os.environ['GITHUB_REPOSITORY'], os.environ['GH_TOKEN'])
        publish(api, config, args.folder)

if __name__ == '__main__':
    main()
