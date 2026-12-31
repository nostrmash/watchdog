import argparse
import hashlib
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
ACCOUNT_ID = os.environ.get('CLOUDFLARE_ACCOUNT_ID', '')
WRANGLER = os.environ.get('WATCHDOG_PHASE3_WRANGLER', 'wrangler')

ARCHIVE_HASH = '933ee72b243643587aea4e1a402725bdc433f89809e2c2b298ee4ca9188b5a33'
WASM_HASH = '0b6e37128464febf5f9bbf8ffdc7daf2bd0c080f90ac5b39eaec38cfb6a78b47'
PREFIX = f'/accounts/{ACCOUNT_ID}'


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def credentials():
    token = os.environ.get('CLOUDFLARE_API_TOKEN', '')
    if not re.fullmatch(r'[A-Za-z0-9_-]{20,256}', token):
        raise SystemExit('Provision the scoped Cloudflare token in the runner environment.')
    return token


def request(path, method='GET', payload=None):
    opener = urllib.request.build_opener(NoRedirect(), urllib.request.ProxyHandler({}))
    req = urllib.request.Request('https://api.cloudflare.com/client/v4' + path,
        headers={'Authorization': 'Bearer ' + credentials(), 'Accept': 'application/json', 'Content-Type': 'application/json'},
        method=method, data=json.dumps(payload).encode() if payload is not None else None)
    try:
        with opener.open(req, timeout=30) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        try:
            return error.code, json.load(error)
        except (ValueError, TypeError):
            return error.code, {}


WRAPPER = '''
import production from './crates/watchdog-worker/production.mjs';
import { MarmotSender as CompatibleSender } from './crates/watchdog-marmot-worker/worker/build/worker/shim.mjs';
const sender = 'phase3b-hosted-smoke';
const operations = new Set(['readiness', 'onboard', 'key_package', 'publication', 'status']);
export class MarmotSender {
  constructor(state, env) {
    this.state = state;
    this.sender = new CompatibleSender(state, env);
  }
  fetch(request) {
    if (new URL(request.url).pathname === '/qualification-restart') {
      this.state.abort('synthetic qualification cold restart');
    }
    return this.sender.fetch(request);
  }
}
export default {
  async fetch(request, env, ctx) {
    const path = new URL(request.url).pathname;
    if (path === '/healthz' && request.method === 'GET') return production.fetch(request, env, ctx);
    if (request.method !== 'POST' || request.headers.get('authorization') !== `Bearer ${env.MARMOT_OPERATOR_TOKEN}`) {
      return new Response('denied', { status: 403 });
    }
    const stub = env.MARMOT_SENDER.getByName(sender);
    if (path === '/qualification-restart') {
      try {
        return await stub.fetch('https://qualification.internal/qualification-restart', {method: 'POST'});
      } catch {
        return Response.json({restartRequested: true});
      }
    }
    if (path !== '/qualification') return new Response('not found', {status: 404});
    const raw = await request.text();
    if (raw.length > 16384) return new Response('body limit', {status: 413});
    const body = JSON.parse(raw);
    if (!operations.has(body.op) || body.publish || (body.relays ?? []).length) {
      return new Response('outside the synthetic workload', {status: 403});
    }
    const headers = {'content-type': 'application/json', authorization: request.headers.get('authorization')};
    return stub.fetch(`https://qualification.internal/marmot?sender=${sender}`, {method:'POST', headers, body:raw});
  },
};
'''


def require(value, message):
    if not value:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tracked(relpath):
    return subprocess.check_output(['git', 'show', f'bca68470a561ff994b8a50ece024760e5c7a40d1:{relpath}'], cwd=REPO)


def tooling_env():
    env = dict(os.environ, WRANGLER_SEND_METRICS='false')
    for key in ('CLOUDFLARE_API_TOKEN', 'CLOUDFLARE_API_KEY', 'CLOUDFLARE_EMAIL', 'CF_API_TOKEN', 'CF_ACCOUNT_ID'):
        env.pop(key, None)
    return env


def tool_versions():
    env = tooling_env()
    versions = {
        'node': subprocess.check_output(['node', '--version'], env=env, text=True, timeout=15).strip(),
        'wrangler': subprocess.check_output([WRANGLER, '--version'], env=env, text=True, timeout=15).strip(),
    }
    require(versions == {'node':'v26.13.1', 'wrangler':'4.177.0'}, 'Use preinstalled Node 26.13.1 and Wrangler 4.177.0')
    return versions


def wrangler_env():
    return dict(tooling_env(), CLOUDFLARE_API_TOKEN=credentials(), CLOUDFLARE_ACCOUNT_ID=ACCOUNT_ID)


def deploy_command(directory, log, *args):
    for attempt in range(3):
        with log.open('wb' if attempt == 0 else 'ab') as output:
            result = subprocess.run([WRANGLER, *args], env=wrangler_env(), cwd=directory,
                stdout=output, stderr=subprocess.STDOUT, timeout=240)
        if result.returncode == 0:
            return
        if args[0] != 'deploy' or not re.search(r'code: 10007|429 Too Many Requests',
                                              log.read_text(errors='replace')):
            break
        time.sleep(3 * (attempt + 1))
    raise RuntimeError(f'Wrangler {args[0]} failed. See {log.name}.')



def api(path, method='GET', payload=None, expected=(200,)):
    status, data = request(PREFIX + path, method, payload)
    if status not in expected or not data.get('success'):
        codes = [item.get('code') for item in data.get('errors', [])]
        raise RuntimeError(f'Cloudflare {method} returned HTTP {status}, service codes {codes}')
    return data['result']


def make_keys():
    code = "const key = require('node:crypto').createECDH('secp256k1'); key.generateKeys(); console.log(JSON.stringify({secret:key.getPrivateKey('hex').padStart(64,'0'),pubkey:key.getPublicKey('hex','compressed').slice(2)}));"
    return json.loads(subprocess.check_output(['node', '-e', code]))


def call(origin, path, token=None, body=None, grant=None):
    require(re.fullmatch(r'https://marmot-qualification-[a-f0-9]{10}\.[a-z0-9-]+\.workers\.dev', origin),
        'Unexpected hosted qualification origin')
    config = ['header = "Accept: application/json"']
    if token:
        require(re.fullmatch(r'[a-f0-9]{64}', token), 'Invalid ephemeral operator token')
        config.append(f'header = "Authorization: Bearer {token}"')
    if grant:
        require(re.fullmatch(r'[a-f0-9]{64}', grant), 'Invalid ephemeral activation grant')
        config.append(f'header = "X-Watchdog-Persistence-Authorization: Bearer {grant}"')
    started = time.monotonic()
    with tempfile.NamedTemporaryFile(mode='w', prefix='qualification-request-') as payload:
        if body is not None:
            json.dump(body, payload)
            payload.flush()
            config.extend(['header = "Content-Type: application/json"', f'data-binary = "@{payload.name}"'])
        result = subprocess.run(['curl', '--noproxy', '*', '--silent', '--show-error', '--max-time', '20',
            '--config', '-', '--write-out', '\n%{http_code}', origin + path],
            input='\n'.join(config) + '\n', capture_output=True, text=True, timeout=25)
    if result.returncode:
        raise RuntimeError(f'HTTPS request failed with curl exit {result.returncode}')
    text, code = result.stdout.rsplit('\n', 1)
    try:
        content = json.loads(text)
    except (ValueError, TypeError):
        content = {}
    return int(code), content, round((time.monotonic() - started) * 1000)


def cleanup_verified(path):
    for attempt in range(5):
        status, data = request(PREFIX + path, 'DELETE')
        if status == 404 or (status == 200 and data.get('success')):
            if request(PREFIX + path)[0] == 404:
                return True
        elif status not in (429, 500, 502, 503, 504):
            return False
        time.sleep(1 + attempt)
    return False



def remove_worker(path):
    namespaces = None
    try:
        status, metadata = request(PREFIX + path + '/settings')
        if status == 200 and metadata.get('success'):
            namespaces = [
                binding.get('namespace_id', '')
                for binding in metadata['result'].get('bindings', [])
                if binding.get('type') == 'durable_object_namespace'
            ]
            if not all(re.fullmatch(r'[a-f0-9]{32}', identifier) for identifier in namespaces):
                namespaces = None
        elif status == 404:
            namespaces = []
    finally:
        worker_removed = cleanup_verified(path)
    namespace_verified = namespaces is not None and all(
        request(PREFIX + f'/workers/durable_objects/namespaces/{item}/objects?limit=1')[0] == 404
        for item in namespaces
    )
    return worker_removed, namespace_verified


def cleanup_resources(summary, worker_paths, database_id):
    for label, path in worker_paths.items():
        try:
            summary[label + 'Removed'], summary[label + 'NamespacesVerifiedRemoved'] = remove_worker(path)
        except Exception:
            summary[label + 'Removed'] = False
    if database_id:
        try:
            summary['databaseRemoved'] = cleanup_verified(f'/d1/database/{database_id}')
        except Exception:
            summary['databaseRemoved'] = False


def unpack(archive, work, wasm_hash=WASM_HASH):
    with tarfile.open(archive) as bundle:
        for member in bundle:
            relative = Path(member.name)
            require(not relative.is_absolute() and '..' not in relative.parts, 'Unsafe release artifact path')
            target = work / relative
            if member.isdir():
                target.mkdir(exist_ok=True, parents=True)
            elif member.isfile():
                target.parent.mkdir(exist_ok=True, parents=True)
                with bundle.extractfile(member) as file, target.open('xb') as output:
                    shutil.copyfileobj(file, output)
            else:
                raise RuntimeError('Unexpected release artifact member type')
    wasm = work / 'crates/watchdog-marmot-worker/worker/build/index_bg.wasm'
    require(digest(wasm) == wasm_hash, 'Intended release WASM hash mismatch')
    preexisting = set(work.glob('wrangler.*'))
    require(not preexisting, 'Unexpected config in release archive')
    (work / 'crates/watchdog-worker/production.mjs').write_bytes(tracked('crates/watchdog-worker/production.mjs'))
    (work / 'migrations').mkdir()
    for path in sorted((REPO / 'migrations').glob('*.sql')):
        (work / 'migrations' / path.name).write_bytes(tracked('migrations/' + path.name))


def main(archive, evidence):
    os.umask(0o077)
    require(re.fullmatch(r'[a-f0-9]{32}', ACCOUNT_ID), 'Select the authorized qualification account explicitly.')
    credentials()
    require(digest(archive) == ARCHIVE_HASH, 'CI release archive hash mismatch')
    versions = tool_versions()
    name = 'marmot-qualification-' + secrets.token_hex(5)
    out = evidence / name
    out.mkdir()
    require(re.fullmatch(r'marmot-qualification-[a-f0-9]{10}', name), 'Invalid isolated name')
    worker_path = f'/workers/scripts/{name}'
    require(request(PREFIX + worker_path)[0] == 404, 'Disposable Worker name is not confirmed unused')
    subdomain = api('/workers/subdomain')['subdomain']
    require(re.fullmatch(r'[a-z0-9-]+', subdomain), 'Unexpected Workers subdomain')
    origin = f'https://{name}.{subdomain}.workers.dev'
    worker_upload_attempted = False
    database_id = None
    summary = {'name': name, 'writerWasmSha256': WASM_HASH, 'bundleSha256': ARCHIVE_HASH, 'toolVersions':versions}
    try:
        with tempfile.TemporaryDirectory(prefix='watchdog-hosted-qualification-') as scratch:
            work = Path(scratch)
            unpack(archive, work)
            (work / 'qualification.mjs').write_text(WRAPPER)
            db = api('/d1/database', 'POST', {'name': name}, expected=(200, 201))
            require(db['name'] == name and re.fullmatch(r'[0-9a-f-]{36}', db['uuid']), 'D1 creation did not return the isolated identity')
            database_id = db['uuid']
            (out / 'resource-identities.json').write_text(json.dumps({'worker': name, 'database': database_id})+'\n')
            (work / 'wrangler.toml').write_text(f'''name = "{name}"
main = "qualification.mjs"
compatibility_date = "2026-11-22"
compatibility_flags = ["nodejs_compat", "disallow_importable_env"]
workers_dev = true
preview_urls = false

[limits]
cpu_ms = 1500

[observability]
enabled = true
head_sampling_rate = 1

[vars]
ENVIRONMENT = "qualification"
WATCHDOG_ENABLED = "false"
ALERTS_ENABLED = "false"
ENABLE_NIP17 = "false"
MARMOT_ALLOW_LOOPBACK = "0"

[[d1_databases]]
binding = "DB"
database_name = "{name}"
database_id = "{database_id}"
migrations_dir = "migrations"

[[durable_objects.bindings]]
name = "MARMOT_SENDER"
class_name = "MarmotSender"

[[migrations]]
tag = "marmot-v1"
new_sqlite_classes = ["MarmotSender"]
''')
            operator = secrets.token_hex(32)
            storage = secrets.token_hex(32)
            (work / 'secrets.json').write_text(json.dumps({'OPERATOR_TOKEN': operator,
                'MARMOT_OPERATOR_TOKEN': operator, 'MARMOT_STORAGE_KEY': storage}))
            deploy_command(work, out / 'migrations.log', 'd1', 'migrations', 'apply', name, '--remote', '--config', 'wrangler.toml')
            deploy_command(work, out / 'dry-run.log', 'deploy', '--dry-run', '--config', 'wrangler.toml')
            worker_upload_attempted = True
            deploy_command(work, out / 'deploy.log', 'deploy', '--config', 'wrangler.toml', '--secrets-file', 'secrets.json')
            consecutive = 0
            for attempt in range(22):
                try:
                    status, health, ms = call(origin, '/healthz')
                    if status == 200 and health.get('runtime') == 'cloudflare':
                        gate, _, _ = call(origin, '/qualification', body={'op':'readiness'})
                        require(gate in (403, 404), f'Anonymous authority probe returned HTTP {gate}')
                        if gate == 403:
                            consecutive += 1
                            if consecutive == 3:
                                summary['healthWallMs'] = ms
                                break
                        else:
                            consecutive = 0
                    else:
                        consecutive = 0
                        print(f'Disposable health check: HTTP {status}, Cloudflare runtime marker {health.get("runtime") == "cloudflare"}', flush=True)
                except ValueError:
                    consecutive = 0
                time.sleep(3)
            require('healthWallMs' in summary, 'Disposable route did not serve three verified health and authorization probes')
            def op(op_name, **fields):
                body = {'op':op_name, **fields}
                for attempt in range(3):
                    status, value, elapsed = call(origin, '/qualification', operator, body)
                    if status != 404 or value:
                        return status, value, elapsed
                    time.sleep(1)
                return status, value, elapsed
            status, _, _ = op('readiness')
            require(status != 200, 'A newly provisioned namespace already has authority')
            sender, recipient = make_keys(), make_keys()
            status, account, onboard_ms = op('onboard', senderSecretHex=sender['secret'], recipient=recipient['pubkey'], operationId='hosted-smoke-onboard')
            require(status == 200 and account.get('ok') and account.get('pubkey') == sender['pubkey'], f'Synthetic onboarding refused with HTTP {status}')
            status, package, package_ms = op('key_package')
            require(status == 200 and package.get('event', {}).get('id'), f'KeyPackage preparation refused with HTTP {status}')
            status, before, read_ms = op('readiness')
            require(status == 200 and before.get('pubkey') == sender['pubkey'], 'Readiness did not confirm the intended identity')
            restarted = call(origin,'/qualification-restart',operator,{})
            require(restarted[0] == 200 and restarted[1].get('restartRequested'), 'Durable Object cold restart failed')
            status, retried, retry_ms = op('key_package')
            require(status == 200 and package['event'] == retried.get('event'), 'Cold retry changed the signed KeyPackage event')
            status, after, reopen_ms = op('readiness')
            require(status == 200 and after.get('pubkey') == before.get('pubkey'), 'Readiness identity changed after cold reopening')
            summary.update({'exactColdKeyPackageRetry':True, 'storageFormat':after.get('storageFormat'),
                'sqliteDatabaseBytes':after.get('storageCapacity', {}).get('sqliteDatabaseBytes'),
                'onboardWallMs':onboard_ms, 'keyPackageWallMs':package_ms, 'keyPackageRetryWallMs':retry_ms,
                'readinessWallMs':read_ms, 'reopenedReadinessWallMs':reopen_ms})
    finally:
        cleanup_resources(summary, {'worker': worker_path} if worker_upload_attempted else {}, database_id)
        (out / 'measurements.json').write_text(json.dumps(summary, indent=2)+'\n')
        print(json.dumps(summary), flush=True)
        require(all(value for key, value in summary.items() if key.endswith('Removed')),
                'Disposable cleanup did not verify')



if __name__ == '__main__':
    def interrupted(*args):
        raise SystemExit(1)

    parser = argparse.ArgumentParser(description='Run the synthetic Phase 3B hosted release smoke qualification.')
    parser.add_argument('archive', type=Path, help='verified qualified-worker-bundles production-bundles.tar')
    parser.add_argument('evidence', type=Path, help='private local evidence directory')
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, interrupted)
    args.evidence.mkdir(exist_ok=True, parents=True, mode=0o700)
    main(args.archive.resolve(), args.evidence.resolve())
