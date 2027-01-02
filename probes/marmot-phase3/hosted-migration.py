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
import uuid
from pathlib import Path
from urllib.parse import urlsplit

from hosted_qualification import (
    ACCOUNT_ID, ARCHIVE_HASH, PREFIX, WASM_HASH, WRANGLER, WRAPPER, api, call,
    cleanup_resources, credentials, deploy_command, digest, make_keys,
    request, require, tool_versions, tracked, unpack, wrangler_env,
)

PROJECT = 'phase3b-hosted-smoke'
FOREGROUND = 'qualification-foreground'
DIAGNOSTIC_SOURCE = '287402b6ff322460927885ba0a36ebc21e391d10'
DIAGNOSTIC_CONTENT = 'fdc152ef623680374dd161bb764e85bd5ed57e859a5832ae090b88524ebc058b'
DIAGNOSTIC_WASM = 'dcab8a0fd57e872427fd8c04d387b303e2f0ed7838a2ac63eab352b25a82195e'
DIAGNOSTIC_MONITOR_WASM = '7be93c0ebc169a00575757c5f8807fb98c10d9ca4150d2c46c25601d795174d0'
READER_BUILD = 'crates/watchdog-marmot-worker/worker/build/reader-build.txt'
WRITER_WASM = 'crates/watchdog-marmot-worker/worker/build/index_bg.wasm'
MONITOR_WASM = 'crates/watchdog-worker/build/index_bg.wasm'
READER_HASHES = {
    'incompatible': 'c5a7882451db43f0b3b5b24c550097af2a698eb00e50461a417ee57caa68454c',
    'compatible': 'bcb358bc1e093812b1136f50b796caa354e29715c973eb40d9d7b82122606d5a',
}
READER_GLUE_HASHES = {
    'incompatible': 'b6b6b0bdf626c0786b7656e059121d33aa738f9f0f8f1c005584ca920288dc7b',
    'compatible': '337f40431c065503656e34a283b5d835a4292b31246f2eab56bc9d2ab881fe1d',
}
READER_SHIM_HASH = 'ac99177861405a6046923cbacabbd6adfa1853a56d0c679b9f5e09097c2f4728'
CAPACITY_DENSITY_FACT_LIMIT = {96_000_000: 16_384, 1_000_000_000: 200_000}
OPERATIONS = ['onboard','create_group','ingest','send','deliver','reconcile','publication','inspect_operation','status','readiness','recover_replay','key_package','join_welcome','self_update','settle_due']


def entry(role, project, capacity_bytes):
    wrapper = WRAPPER.replace("const sender = 'phase3b-hosted-smoke';", f'const sender = {json.dumps(project)};')
    wrapper = wrapper.replace("['readiness', 'onboard', 'key_package', 'publication', 'status']", json.dumps(OPERATIONS))
    wrapper = wrapper.replace("    if (path !== '/qualification')", '''    if (path === '/qualification-activation') {
      const grant = request.headers.get('x-watchdog-persistence-authorization');
      const expected = JSON.parse(env.MARMOT_PERSISTENCE_ACTIVATION_GRANT).token;
      if (grant !== `Bearer ${expected}`) return new Response('denied', {status:403});
      return stub.fetch(`https://qualification.internal/marmot/persistence-activation?sender=${sender}`, {
        method:'POST', headers:request.headers, body:await request.text()
      });
    }
    if (path === '/qualification-version') return Response.json({role:ROLE});
    if (path !== '/qualification')'''.replace('ROLE',json.dumps(role)))
    wrapper = wrapper.replace('    return this.sender.fetch(request);',
        '    if (new URL(request.url).pathname === \"/qualification-object-version\") return Response.json({role:'
        + json.dumps(role) + '});\n    return this.sender.fetch(request);')
    wrapper = wrapper.replace("    if (path === '/qualification-version')",
        "    if (path === '/qualification-object-version') return stub.fetch('https://qualification.internal/qualification-object-version');\n"
        "    if (path === '/qualification-version')")
    wrapper = wrapper.replace('    const stub = env.MARMOT_SENDER.getByName(sender);', '''
    const defaultSender = sender;
    const selected = new URL(request.url).searchParams.get('project') ?? defaultSender;
    if (selected !== defaultSender && selected !== 'qualification-foreground') {
      return new Response('denied', {status:403});
    }
    const stub = env.MARMOT_SENDER.getByName(selected);''')
    wrapper = wrapper.replace('sender=${sender}', 'sender=${selected}')
    wrapper = wrapper.replace('16384','128000')
    wrapper = wrapper.replace("body.publish || (body.relays ?? []).length", "(body.relays ?? []).some(relay => relay !== env.QUALIFICATION_RELAY)")
    if role == 'scheduled':
        wrapper = wrapper.replace('export default {', 'export default { scheduled: production.scheduled,')
        wrapper = wrapper.replace("    if (path === '/qualification-activation')", '''
    if (path === '/v1/diagnostics/marmot/onboard' || path === '/v1/diagnostics/test-alert') {
      return production.fetch(request, env, ctx);
    }
    if (path === '/qualification-tick') {
      if (env.QUALIFICATION_CRON === 'true') return new Response('cron configured', {status:403});
      await production.scheduled({cron:'* * * * *', scheduledTime:Date.now(), noRetry(){}}, env, ctx);
      return Response.json({tickComplete:true});
    }
    if (path === '/qualification-d1') {
      const row = await env.DB.prepare("SELECT COUNT(*) AS leases FROM scheduler_leases WHERE job_name='marmot-sync:orders'").first();
      const leases = await env.DB.prepare("SELECT job_name, lease_until FROM scheduler_leases WHERE job_name IN ('marmot-sync:orders','marmot-sync:qualification-foreground') ORDER BY job_name").all();
      const foreground = await env.DB.prepare("SELECT id, monitor_id, state, message_state, push_state, message_event_id, push_event_id, created_at, updated_at, message_updated_at, push_updated_at, attempt_count FROM alert_outbox WHERE project_id='qualification-foreground' AND destination='marmot' ORDER BY created_at,id").all();
      const scheduled = await env.DB.prepare("SELECT state, COUNT(*) AS count FROM alert_outbox WHERE project_id='orders' AND destination='marmot' GROUP BY state").all();
      const orders = await env.DB.prepare("SELECT id, state, message_state, push_state, message_event_id, push_event_id FROM alert_outbox WHERE project_id='orders' AND destination='marmot' ORDER BY created_at,id LIMIT 2").all();
      const capacity = await env.DB.prepare(
        "SELECT json_extract(payload_json, '$.view.capacity.trend.fresh') AS fresh, " +
        "json_extract(payload_json, '$.view.capacity.trend.consecutiveComparableDays') AS comparableDays, " +
        "json_extract(payload_json, '$.view.capacity.trend.latestDailySummary.admissionLimit') AS admissionLimit " +
        "FROM upstream_cache WHERE source_key=?"
      ).bind('transport-health/v1/' + defaultSender).first();
      return Response.json({leases:row.leases, states:scheduled.results, orders:orders.results,
        projects:leases.results, foreground:foreground.results, capacity});
    }
    if (path === '/qualification-activation')''')
        wrapper = wrapper.replace("marmot-sync:orders", f"marmot-sync:{project}")
        wrapper = wrapper.replace("project_id='orders'", f"project_id='{project}'")
    elif role == 'inspection':
        wrapper = wrapper.replace('./crates/watchdog-marmot-worker/worker/build/worker/shim.mjs',
                                  './inspection/worker/shim.mjs')
        wrapper = re.sub(r"    if \(path === '/qualification-activation'\) \{.*?\n    \}", '', wrapper,
                         flags=re.DOTALL)
        wrapper = wrapper.replace("    const headers = {'content-type':", '''
    if (body.op !== 'phase3_retained_rehearsal'
      || !['inspect','fixture_message_arrival','fixture_deferred_usage'].includes(body.message?.action)) {
      return new Response('read-only observation', {status:403});
    }
    const headers = {'content-type':''')
        wrapper = wrapper.replace(json.dumps(OPERATIONS),json.dumps(['phase3_retained_rehearsal']))
    elif role == 'capacity-seed':
        wrapper = wrapper.replace('./crates/watchdog-marmot-worker/worker/build/worker/shim.mjs',
                                  './capacity-seed/worker/shim.mjs')
        wrapper = re.sub(r"    if \(path === '/qualification-activation'\) \{.*?\n    \}", '', wrapper,
                         flags=re.DOTALL)
        wrapper = wrapper.replace('https://qualification.internal/marmot?', 'https://127.0.0.1/marmot?')
        wrapper = wrapper.replace(json.dumps(OPERATIONS), json.dumps(['phase2a_history']))
        wrapper = wrapper.replace("    const headers = {'content-type':", '''
    const {index, records} = body.message ?? {};
    if (!Number.isInteger(index) || index < 0 || index > DENSITY_FACT_LIMIT ||
        !['qualify_insert','qualify_lookup'].includes(body.text) ||
        (body.text === 'qualify_insert' && (records !== 128 || index + records > DENSITY_FACT_LIMIT))) {
      return new Response('fixture range refused', {status:400});
    }
    const headers = {'content-type':'''.replace('DENSITY_FACT_LIMIT', str(CAPACITY_DENSITY_FACT_LIMIT[capacity_bytes])))
    elif role not in ('writer','capacity-raise'):
        wrapper = wrapper.replace('./crates/watchdog-marmot-worker/worker/build/worker/shim.mjs', f'./{role}/worker/shim.mjs')
    return wrapper


def relay_config(name):
    return f'''name = "{name}"
main = "relay.mjs"
compatibility_date = "2026-11-26"
workers_dev = true
preview_urls = false

[limits]
cpu_ms = 1500

[[durable_objects.bindings]]
name = "RELAY"
class_name = "FixtureRelay"

[[migrations]]
tag = "fixture-v1"
new_sqlite_classes = ["FixtureRelay"]
'''


def worker_config(name, database_id, relay):
    return f'''name = "{name}"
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
QUALIFICATION_RELAY = "{relay}"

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
'''


def wait_for_role(origin, role, operator):
    consecutive = 0
    for attempt in range(48):
        status, response, _ = call(origin, '/qualification-version', operator, {})
        if attempt in (0, 9, 19, 29, 39):
            print(f'Waiting for disposable {role} route: HTTP {status}, matching SDK role {response.get("role") == role}', flush=True)
        consecutive = consecutive + 1 if status == 200 and response.get('role') == role else 0
        if consecutive == 3:
            return
        time.sleep(3)
    raise RuntimeError(f'Disposable route did not serve the deployed {role} version')


def tail(work, name, target):
    with target.open('wb') as messages:
        with target.with_suffix('.errors').open('wb') as errors:
            return subprocess.Popen([WRANGLER,'tail',name,'--config','wrangler.toml','--format','json'],cwd=work,
                env=wrangler_env(),stdout=messages,stderr=errors,start_new_session=True)


def tail_summary(path):
    if not path.exists(): return {'sampleCount':0}
    data=path.read_text(errors='replace')
    decoder=json.JSONDecoder()
    cpu=[]; wall=[]; events=0; replay=[]; scheduled=[]; retention=[]
    index=0
    while (start:=data.find('{',index))!=-1:
        try: event,index=decoder.raw_decode(data,start)
        except ValueError:
            index=start+1
            continue
        if isinstance(event,dict) and 'outcome' in event:
            events += 1
            if isinstance(event.get('cpuTimeMs'),(int,float)): cpu.append(event['cpuTimeMs'])
            if isinstance(event.get('wallTimeMs'),(int,float)): wall.append(event['wallTimeMs'])
            timestamp = event.get('eventTimestamp')
            if isinstance(event.get('event'),dict) and 'scheduledTime' in event['event']:
                scheduled.append({'timestamp':timestamp,'outcome':event['outcome']})
            for record in event.get('logs',[]):
                for message in record.get('message',[]):
                    if not isinstance(message,str) or not message.startswith('{'):
                        continue
                    try:
                        parsed = json.loads(message)
                    except ValueError:
                        continue
                    if parsed.get('event')=='marmot_recovery_cycle':
                        replay.append({'timestamp':timestamp,**{key:parsed.get(key) for key in
                            ('projectId','state','steps','batches','settledOutputs','settledChats',
                             'custodyTransferred','elapsedMs','reads','writes','readBytes','writtenBytes',
                             'nativeYields','maxNativeYieldProbes')}})
                    if parsed.get('event')=='marmot_retention':
                        retention.append({'timestamp':timestamp,**{key:parsed.get(key) for key in
                            ('projectId','omittedRetiredPreparationBytes','retiredMwg5SourceBytes','elapsedMs')}})
    return {'eventCount':events,'cpuSampleCount':len(cpu),'cpuMaxMs':max(cpu,default=None),
        'wallSampleCount':len(wall),'wallMaxMs':max(wall,default=None),'recoveryCycles':replay,
        'scheduled':scheduled,'retention':retention}


def relay_events(relay, filter):
    require(re.fullmatch(r'wss://marmot-qualification-[a-f0-9]{10}\.[a-z0-9-]+\.workers\.dev/[a-f0-9]{48}', relay),
        'unexpected synthetic relay URL')
    script = r"""
const socket = new WebSocket(process.env.FIXTURE_RELAY);
const filter = JSON.parse(require('node:fs').readFileSync(0,'utf8'));
const timer = setTimeout(() => process.exit(2), 10000);
const found = [];
socket.addEventListener('open', () => socket.send(JSON.stringify(['REQ','fixture',filter])));
socket.addEventListener('message', e => {
  const frame = JSON.parse(e.data);
  if (frame[0] === 'EVENT') found.push(frame[2]);
  if (frame[0] === 'EOSE') {
    clearTimeout(timer);
    process.stdout.write(JSON.stringify(found), () => process.exit(0));
  }
});
socket.addEventListener('error', () => process.exit(3));
"""
    for attempt in range(3):
        result=subprocess.run(['node','-e',script],input=json.dumps(filter),capture_output=True,text=True,
            env=dict(os.environ,FIXTURE_RELAY=relay),timeout=15)
        if result.returncode == 0:
            return json.loads(result.stdout)
        if result.returncode not in (2, 3) or attempt == 2:
            break
        time.sleep(1)
    raise RuntimeError('Could not query the isolated relay')


def relay_event(relay, event_id):
    found=relay_events(relay,{'ids':[event_id]})
    require(len(found)==1 and found[0]['id']==event_id,'The isolated relay lost the exact signed event')
    return found[0]


def exercise(args, deploy, origin, relay, operator, grant, summary, out):
    sender=make_keys()
    with subprocess.Popen([str(args.peer.resolve())],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,bufsize=1) as native:
        def peer(action,**fields):
            native.stdin.write(json.dumps({'op':action,**fields})+'\n')
            native.stdin.flush()
            result=json.loads(native.stdout.readline())
            require('error' not in result, f'Native peer {action} failed')
            return result
        def op(action,expected=200,project=None,**fields):
            body={'op':action,**fields}
            for attempt in range(5):
                route = '/qualification' + (f'?project={project}' if project else '')
                code,data,elapsed=call(origin,route,operator,body)
                if data or code not in (404,500,502,503,504) or action=='recover_replay':
                    break
                print(f'Retrying exact {action} after unstructured HTTP {code}', flush=True)
                time.sleep(2)
            failure=data.get('failure') or {}
            reason=failure.get('code') or failure.get('reason') or data.get('error') or data.get('messagePhase')
            allowed = (expected,) if isinstance(expected, int) else expected
            require(code in allowed,f'Hosted {action}: HTTP {code}, status {reason}')
            summary.setdefault('clientWallMs',{}).setdefault(action,[]).append(elapsed)
            return data
        def activate(source, target, gen, revision, action, expected=200):
            params={'project':args.project,'accountHex':sender['pubkey'],'expectedGeneration':gen,'expectedRevision':revision,
                'source':source,'target':target,'action':action,'approvalId':'isolated-hosted-phase3b'}
            for attempt in range(5):
                status,data,elapsed=call(origin,'/qualification-activation',operator,params,grant)
                if data or status not in (404,500,502,503,504):
                    break
                if action == 'promote':
                    current = op('readiness')
                    observed_revision = current.get('storageCapacity', {}).get('committedRevision')
                    if observed_revision is None:
                        observed_revision = op('status').get('revision')
                    if observed_revision != revision:
                        formats = {'MWGP':'granular_publications_v1', 'MWG5':'granular_publications_v5_outcomes',
                                   'MWIL':'granular_live_v5_inactive'}
                        require(expected == 200 and observed_revision == revision + 1
                            and current.get('storageFormat') == formats[target],
                            'Ambiguous promotion could not be reconciled with committed authority')
                        summary.setdefault('reconciledPromotionResponses', []).append(target)
                        return {'revision':observed_revision}
                print(f'Retrying exact {action} after unstructured HTTP {status}', flush=True)
                time.sleep(2)
            require(status==expected,f'Hosted {source}->{target} {action}: HTTP {status}, status {data.get("error") or (data.get("failure") or {}).get("code")}')
            summary.setdefault('clientWallMs',{}).setdefault(source+'-'+action,[]).append(elapsed)
            return data
        def revision():
            status=op('status')
            current=status.get('revision')
            require(isinstance(current,int) and current>0,'Missing authoritative revision')
            return current
        def inspect_group(group):
            return op('phase3_retained_rehearsal',groupIdHex=group,message={'action':'inspect'})
        def restart():
            for _ in range(5):
                status, response, _ = call(origin, '/qualification-restart', operator, {})
                if status == 200 and response.get('restartRequested'):
                    return
                if response or status not in (404, 500, 502, 503, 504):
                    break
                time.sleep(2)
            raise RuntimeError(f'Hosted Durable Object restart was not confirmed: HTTP {status}')
        package=peer('package')
        background_recipient = package['pubkey']
        op('onboard',senderSecretHex=sender['secret'],recipient=package['pubkey'],relays=[relay],operationId='hosted-onboard')
        welcome=op('create_group',relays=[relay],operationId='hosted-welcome',publish=True,
            members=[{'bytesHex':package['bytesHex'],'protocolProfile':'current','eventIdHex':secrets.token_hex(32)}])
        require(welcome.get('messagePhase')=='relay_accepted','Hosted Welcome was not accepted by the isolated relay')
        group=welcome['groupIdHex']
        require(peer('join',message=relay_event(relay,welcome['messageEventId']))['group']==group,'Native peer did not install the hosted Welcome')
        count = args.messages
        for i in range(count):
            text=f'hosted native ingress {i}'
            event=peer('send',group=group,text=text)['message']
            heard=op('ingest',message=event)
            require(heard.get('chats')==[text], 'Hosted account did not project native ingress exactly')
        summary['nativeMessagesBeforeMigration']=count
        print(f'{count} signed native messages processed before migration', flush=True)
        old_revision=revision()
        activate('MWDO','MWGP',0,old_revision,'preflight')
        activate('MWDO','MWGP',0,old_revision,'stage')
        for _ in range(16):
            if activate('MWDO','MWGP',0,old_revision,'validate').get('historyReady'):
                break
        else: raise RuntimeError('Initial synthetic history validation did not finish')
        activate('MWDO','MWGP',0,old_revision,'promote')
        print('MWGP installed in the disposable account', flush=True)
        current=revision()
        activate('MWGP','MWG5',1,current,'preflight')
        # MWGP history conversion walks 256 buckets in 16-bucket steps,
        # then validates the same buckets. The fixture has no retired history.
        previous=(-1,-1)
        for history_steps in range(1,35):
            result=activate('MWGP','MWG5',1,current,'stage')
            cursor=(int(result['validation']),result['nextBucket'])
            require(cursor>previous,'Hosted history conversion cursor did not advance')
            previous=cursor
            if result.get('ready'):
                break
        else: raise RuntimeError('Hosted MWG5 preparation did not finish its two bucket sweeps')
        summary['mwg5HistorySteps']=history_steps
        activate('MWGP','MWG5',1,current,'promote')
        print('MWG5 installed in the disposable account', flush=True)
        require(op('readiness').get('storageFormat')=='granular_publications_v5_outcomes','Hosted MWG5 source was not installed')
        if args.near_profile or args.combined or args.combined_pressure:
            # Match the local near-ceiling fixture's signed application payload.
            target = 1_710_000
            for index in range(768):
                text = f'legacy signed history {index}' + (' phase-3 migration fixture' * 100)
                event = peer('send', group=group, text=text)['message']
                require(op('ingest', message=event).get('chats') == [text],
                        'Hosted near-profile ingestion changed native chat')
                if index % 4 == 3:
                    size = op('readiness')['storageCapacity']['granularProtocolSealedBytes']['used']
                    if index % 64 == 63:
                        print(f'{index + 1} new signed inputs, {size} sealed source bytes', flush=True)
                    if size >= target:
                        break
            else:
                raise RuntimeError('Hosted source did not reach near-ceiling target')
            count += index + 1
            summary.update({'nativeMessagesBeforeMigration':count, 'sourcedHistoryTarget':target})
            print(f'{count} signed chats at {size} sealed source bytes', flush=True)
        if args.combined or args.fairness or args.combined_pressure or args.dense:
            package = op('key_package')
            secondary = peer('create_secondary', event=package['event'], recipient=sender['pubkey'], relay=relay)
            require(op('join_welcome', welcome=secondary['welcome']).get('joined'),
                    'Hosted second conversation did not install its native Welcome')
            secondary_group = secondary['group']
            require(group != secondary_group and op('status').get('groups') == 2,
                    'Combined profile requires two installed conversations')
            if not args.dense:
                future = peer('secondary_update', group=secondary_group, text='deferred through hosted migration')
                require(op('ingest', message=future['message']).get('chats') == [],
                        'Future-epoch input became visible before the enabling commit')
        params={'groupIdHex':group,'operationId':'hosted-pending','text':'exact hosted pending chat'}
        prepared=op('send',**params)
        event_id=prepared['messageEventId']
        if args.combined_pressure:
            registration = peer('register_push', group=group, relay=relay)['message']
            op('ingest',message=registration)
            require(op('readiness').get('recipientTokenCount')==1,'Combined pressure push token missing')
            op('key_package',publish=True)
            held_chats = [(params,event_id)]
            for index in (1, 2):
                chat = {'groupIdHex':group,'operationId':f'combined-held-{index}','text':f'held chat {index}'}
                held_chats.append((chat,op('send',**chat)['messageEventId']))
            update = {'groupIdHex':group,'operationId':'combined-output-update'}
            staged_update = op('self_update',**update)
            inbound = peer('send',group=group,text='projected output under migration pressure')['message']
            require(op('ingest',message=inbound).get('chats')==[],
                    'Pending SelfUpdate did not hold the native chat')
            published_update = op('self_update',publish=True,**update)
            require(published_update['messageEventId']==staged_update['messageEventId']
                    and published_update['messagePhase']=='relay_accepted',
                    'Exact SelfUpdate did not publish and confirm')
            peer('ingest',message=relay_event(relay,published_update['messageEventId']))
            peer('settle',group=group)

        stable=revision()
        info=activate('MWG5','MWIL',1,stable,'preflight')
        require(info['liveMessageCount']>=count,'Hosted migration preflight lost native messages')
        summary['migrationPreflight']={k:info.get(k) for k in ('sourceSealedBytes','liveMessageCount','liveMessageSealedBytes','sqliteDatabaseBytes','settlementReserveBytes','pendingOutputSealedBytes','imageSealedBytes','typedOpenMlsSealedBytes')}
        if args.combined_pressure:
            require(info.get('pendingOutputSealedBytes',0)>0,'MWG5 source did not hold a genuine projected output')
        activate('MWG5','MWIL',1,stable,'stage')
        refused=activate('MWG5','MWIL',1,stable,'promote',409)
        require(refused.get('error')=='incomplete_stage','Hosted stage fence did not recognize an incomplete import')
        restart()
        print('Restarted the Durable Object during granular staging', flush=True)
        require(revision()==stable,'Hosted staged source authority changed across abort')
        after=activate('MWG5','MWIL',1,stable,'preflight')
        require(after.get('stagedMessages',0)>0,'Hosted staged progress lost after restart')
        steps=1
        maximum_write=0
        peak=info.get('sqliteDatabaseBytes',0)
        if args.combined_pressure:
            summary['pressureStageSamples'] = []
        while steps<128:
            progress=activate('MWG5','MWIL',1,stable,'stage')
            steps+=1
            maximum_write=max(maximum_write,progress.get('trace',{}).get('payloadWritten',0))
            check=op('readiness')['storageCapacity']
            require(check['committedRevision']==stable,'Migration exposed staged authority')
            peak=max(peak,check.get('sqliteDatabaseBytes',0))
            if args.combined_pressure:
                summary['pressureStageSamples'].append({
                    'step':steps, 'sqliteBytes':check['sqliteDatabaseBytes'],
                    'sealedWriteBytes':progress.get('trace',{}).get('payloadWritten',0),
                    'stagedRows':progress.get('stagedMessages')})
            if progress.get('ready'): break
        else: raise RuntimeError('Hosted staged migration did not finish within bounded fixture')
        promoted=activate('MWG5','MWIL',1,stable,'promote')
        require(promoted['revision']==stable+1,'Hosted migration did not advance exactly once')
        settled_format=op('readiness')
        require(settled_format.get('storageFormatVersion')==5,'Hosted granular format did not activate')
        require(op('publication',operationId='hosted-pending')['messageEventId']==event_id,'Hosted migration changed the pending event identity')
        summary.update({'migrationSteps':steps,'largestStagedWriteBytes':maximum_write,'peakStagingDatabaseBytes':peak,
            'promotedDatabaseBytes':settled_format['storageCapacity'].get('sqliteDatabaseBytes'),
            'promotionTrace':promoted.get('trace'), 'promotedRevision':promoted['revision']})
        print(f'Promoted {count} signed inputs to MWIL in {steps} staging steps', flush=True)
        if args.dense:
            dense = peer('competing_commits', group=secondary_group)
            commits = dense['commits']
            require(len(commits)==65 and len({item['id'] for item in commits})==65,
                    'Expected 65 genuinely distinct native competing commits')
            results = []
            progress = {'candidates':65,'sourceEpoch':dense['epoch'],'stepsBeforeCold':results,'owned':0}
            summary['denseGraph'] = progress
            def step():
                result = op('recover_replay')['recovery']
                results.append({key:result[key] for key in ('state','nativeYieldProbes','custody','reads','writes',
                    'readBytes','writtenBytes','chats') if key in result})
                if result.get('state')=='convergence_pending':
                    time.sleep(0.35)
                return result

            def orders_lease():
                code, metadata, _=call(origin,'/qualification-d1',operator,{})
                if code==200:
                    return next((row['lease_until'] for row in metadata['projects']
                                 if row['job_name']=='marmot-sync:orders'),0)
                return 0

            def await_scheduled_lease(previous, label):
                # Cron configuration propagates separately from native execution.
                # Start the recovery allowance only after a real scheduled lease.
                start = time.monotonic()
                for _ in range(72):
                    lease = orders_lease()
                    if lease>previous:
                        progress.setdefault('scheduledStarts',{})[label]={
                            'leaseUntil':lease,'waitMs':round((time.monotonic()-start)*1000)}
                        return
                    time.sleep(15)
                raise RuntimeError(f'No hosted scheduler lease during {label}')

            def cron_recovery():
                for _ in range(76):
                    if orders_lease() and op('status').get('recoveryRunnable') is False:
                        return
                    time.sleep(15)
                raise RuntimeError('Hosted scheduler did not finish cold native recovery')

            def cold_reopen(result):
                at_yield=op('status')
                require(at_yield.get('recoveryRunnable') is True, 'Yield had no remaining canonical recovery work')
                require(op('publication',operationId=params['operationId'])['messageEventId']==event_id,
                        'Native yield lost the independent pending publication')
                restart()
                after_abort=op('status')
                require(after_abort['revision']==at_yield['revision'] and after_abort.get('recoveryRunnable') is True,
                        'Cold abort lost the committed native yield checkpoint')
                accepted = op('send',publish=True,**params)
                require(accepted['messageEventId']==event_id and accepted['messagePhase']=='relay_accepted'
                        and peer('ingest',message=relay_event(relay,event_id))['chats']==[params['text']],
                        'Exact independent publication did not settle during native recovery')
                progress.update({'ownedAtYield':progress['owned'],'probesAtYield':result['nativeYieldProbes'],
                    'abortedRevision':after_abort['revision'],'abortedAtMs':round(time.time()*1000),
                    'independentPendingEventSettled':True})
                deploy('scheduled',(sender,{'pubkey':background_recipient}))
                for _ in range(8):
                    mode, answer, _ = call(origin,'/v1/diagnostics/marmot/onboard',operator,
                        {'projectId':'orders','operationId':'cron-dense-onboard'})
                    if mode in (200,202) and answer.get('connected'):
                        break
                    time.sleep(2)
                else:
                    raise RuntimeError('Hosted dense scheduler failed to onboard')
                await_scheduled_lease(0,'coldCohort')
                cron_recovery()
                progress['coldCohortSettledRevision']=revision()
                progress['coldCohortSettledAtMs']=round(time.time()*1000)

            for item in commits:
                for _ in range(24):
                    code, response, _ = call(origin,'/qualification',operator,{'op':'ingest','message':item['transport']})
                    if code==200:
                        require(response.get('custody')=='retained','Native Commit did not enter durable custody')
                        progress['owned'] += 1
                        break
                    if code in (404,500,502,503,504) and not response:
                        time.sleep(2)
                        continue
                    require(code==400 and (response.get('failure') or {}).get('code')=='storage_capacity_exhausted',
                            'Unexpected native Commit admission refusal')
                    progress['boundedCustodyDeferral'] = True
                    if 'ownedAtYield' in progress:
                        cron_recovery()
                    else:
                        result=step()
                        if args.dense_split_cold and result.get('nativeYieldProbes'):
                            cold_reopen(result)
                else:
                    raise RuntimeError('Native custody did not free a slot within the bounded drive')
            if 'ownedAtYield' not in progress:
                for _ in range(140):
                    result=step()
                    if result.get('nativeYieldProbes',0)>0:
                        cold_reopen(result)
                        break
                    require(result.get('state')!='idle','65 admitted candidates completed without a native yield')
                else:
                    raise RuntimeError('No ordinary-budget native yield within the hosted fixture')
            cron_recovery()
            final_revision = revision()
            progress['graphSettledAtMs'] = round(time.time()*1000)
            deploy('inspection')
            require(inspect_group(secondary_group)['revision']==final_revision,
                    'Read-only inspection changed authority')
            observed = {}
            rows = []
            unexpected = []
            for index, item in enumerate(commits):
                record=op('phase3_retained_rehearsal',groupIdHex=secondary_group,
                          message={'action':'fixture_message_arrival','id':item['id']})
                state=record.get('state') or 'absent'
                rows.append(state)
                observed[state]=observed.get(state,0)+1
                if state not in ('Processed', 'ConvergenceDeferred'):
                    unexpected.append({'inputIndex':index, 'state':state, 'ordinal':record.get('ordinal')})
            progress.update({'finalRevision':final_revision, 'dispositions':observed,
                             'unexpectedDispositions':unexpected})
            require(observed=={'Processed':1,'ConvergenceDeferred':64},
                    f'Hosted competing Commit dispositions diverged: {observed}')
            winning_branch = rows.index('Processed')
            winner=peer('reply_from_branch',group=secondary_group,branch=winning_branch)
            usage=op('phase3_retained_rehearsal',groupIdHex=secondary_group,message={'action':'fixture_deferred_usage'})
            require(usage['rows']==usage['bytes']==0,'Contested commits affected application deferred accounting')
            source=inspect_group(secondary_group)
            require(source['epoch']==winner['epoch']==dense['epoch']+1,
                    'Hosted final epoch disagreed with the native branch')
            require(source['revision']==final_revision,'Read-only ledger inspection changed the account revision')
            progress.update({'winningBranch':winning_branch,'winningEpoch':winner['epoch'],
                'deferredUsageRows':usage['rows']})
            deploy('scheduled',(sender,{'pubkey':background_recipient}))
            require(revision()==final_revision,'Switching from inspection changed authority')
            previous_lease=orders_lease()
            require(op('ingest',message=winner['reply']).get('custody')=='retained','Winning native peer reply was refused')
            progress['peerReplyAdmittedAtMs']=round(time.time()*1000)
            await_scheduled_lease(previous_lease,'winningPeerReply')
            cron_recovery()
            after_reply=revision()
            require(after_reply>final_revision,'Hosted scheduler did not advance after the winning peer reply')
            deploy('inspection')
            reply=op('phase3_retained_rehearsal',groupIdHex=secondary_group,
                     message={'action':'fixture_message_arrival','id':winner['replyId']})
            require(reply['state']=='Processed' and inspect_group(secondary_group)['revision']==after_reply,
                    'Winning native peer reply did not complete canonically before read-only inspection')
            progress['replyRecovered']=True
            progress['afterReplyRevision']=after_reply

        if args.combined_pressure:
            measure = {'fixtureBudget':27_500_000,'sealedOutputBefore':info['pendingOutputSealedBytes']}
            summary['combinedPressure'] = measure
            output_written = promoted.get('trace',{}).get('writeBytesByFamily',{}).get('retained_live_output')
            require(output_written == info['pendingOutputSealedBytes'],'Promotion did not preserve the authentic output body')
            measure['sealedOutputWritten'] = output_written

            def sample():
                current=op('readiness')['storageCapacity']
                return {key:current.get(key) for key in ('sqliteDatabaseBytes','settlementReserveBytes',
                    'remainingElectiveBytes','settlementReserveDeficitBytes','unresolvedJournal')}

            measure['beforePressure']=sample()
            require(measure['beforePressure']['unresolvedJournal']['used']==3,
                    'Combined fixture did not carry all three pending exact publications')
            restart()
            measure['recoverySamples']=[]
            chats = 0
            imported = 0
            for stage in ('projected','deferred'):
                if stage=='deferred':
                    fourth={'groupIdHex':group,'operationId':'combined-held-3','text':'held chat 3'}
                    candidate=op('send',expected=(200,400),**fourth)
                    if candidate.get('messageEventId'):
                        held_chats.append((fourth,candidate['messageEventId']))
                    else:
                        require((candidate.get('failure') or {}).get('code')=='storage_capacity_exhausted',
                                'Fourth preparation did not reach the capacity guard')
                    probe={'groupIdHex':group,'operationId':'combined-pressure-denied',
                           'text':'elective after combined settlement'}
                    before=revision()
                    relay_before={event['id'] for event in relay_events(relay,{'kinds':[445,1059]})}
                    refused=op('send',expected=400,publish=True,**probe)
                    require((refused.get('failure') or {}).get('code')=='storage_capacity_exhausted',
                            f'Unexpected refusal {(refused.get("failure") or {}).get("code")}')
                    relay_after={event['id'] for event in relay_events(relay,{'kinds':[445,1059]})}
                    require(revision()==before and relay_before==relay_after,
                            'Elective refusal changed authority or reached the relay')
                    measure['atRefusal']=sample()
                    require(op('ingest',message=future['commit']).get('custody')=='retained',
                            'Native enabling commit did not enter custody under pressure')
                    restart()
                stage_count = 0
                for _ in range(24):
                    result=op('recover_replay')['recovery']
                    measure['recoverySamples'].append({'stage':stage,'state':result['state'],
                        'chats':result.get('chats',0),'outputPages':result.get('outputPages',0),
                        'outputReadBytes':result.get('outputReadBytes',0),
                        **{key:result[key] for key in ('reads','writes','readBytes','writtenBytes') if key in result},
                        **sample()})
                    stage_count+=result.get('chats',0)
                    if stage=='projected':
                        imported+=result.get('outputReadBytes',0)
                    if (stage=='projected' and result['state'] in ('idle','parked')) or (
                            stage=='deferred' and result['state']=='idle' and stage_count):
                        break
                    time.sleep(0.35)
                require(stage_count==1 and result['state'] in ('idle','parked'),
                        f'{stage} work did not settle once')
                chats+=stage_count
            require(chats==2 and imported>=output_written,'Imported output was not observed under recovery')

            measure['afterSettlements']=[]
            for chat, exact in held_chats:
                response=op('reconcile', operationId=chat['operationId'], publish=True)
                require(response['messageEventId']==exact and response['messagePhase']=='relay_accepted',
                        'Previously admitted exact event did not settle')
                require(response['pushPhase']=='relay_accepted','Previously admitted push did not settle')
                require(peer('inspect_trigger',message=relay_event(relay,response['pushEventId']))['kind']==446,
                        'Synthetic push server did not verify exact trigger')
                require(peer('ingest',message=relay_event(relay,exact))['chats']==[chat['text']],
                        'Native peer could not decrypt the exact settled chat')
                measure['afterSettlements'].append(sample())
            resumed=op('deliver',publish=True,operationId=probe['operationId'],text=probe['text'])
            require(resumed['messagePhase']=='relay_accepted' and resumed['pushPhase']=='relay_accepted',
                    'Previously refused elective work did not resume and settle')
            require(peer('ingest',message=relay_event(relay,resumed['messageEventId']))['chats']==[probe['text']],
                    'Native peer did not decrypt the resumed elective message')
            require(peer('inspect_trigger',message=relay_event(relay,resumed['pushEventId']))['kind']==446,
                    'Synthetic push server did not verify the resumed trigger')
            measure.update({'verifiedExactPublications':len(held_chats),'projectedAndDeferredChats':chats,
                'resumedAfterSettlement':True,'final':sample()})
            require(measure['final']['unresolvedJournal']['used']==0,
                    'Combined fixture left a publication obligation unresolved')
            print('Combined migration pressure and cold settlement passed',flush=True)

        if args.combined:
            restart()
            require(revision() == promoted['revision'], 'Combined fixture changed authority after reopen')
            retry = op('send', **params)
            require(retry['messageEventId'] == event_id, 'Combined fixture changed held publication')
            accepted = op('send', publish=True, **params)
            require(accepted['messageEventId'] == event_id and accepted['messagePhase'] == 'relay_accepted',
                    'Combined fixture could not publish the exact held event')
            require(peer('ingest', message=relay_event(relay, event_id))['chats'] == [params['text']],
                    'Native peer could not decrypt the exact held event')
            require(op('ingest', message=future['commit']).get('custody') == 'retained',
                    'Enabling native commit did not enter durable custody')
            restart()
            chats = 0
            replies = []
            for _ in range(24):
                recovery = op('recover_replay')['recovery']
                chats += recovery.get('chats', 0)
                replies.append(recovery['state'])
                if recovery['state'] == 'idle' and chats:
                    break
                time.sleep(0.35)
            require(chats == 1 and replies[-1] == 'idle', 'Migrated future-epoch input did not settle once')
            require(op('status').get('groups') == 2, 'Combined fixture lost a conversation')
            summary['combinedProfile'] = {'groups':2, 'exactPendingPublication':True,
                'deferredChatsSettled':chats, 'recoveryStates':replies, 'finalRevision':revision()}
        if args.pressure:
            require(revision() == promoted['revision'], 'Intended writer did not retain the migrated authority')
        if args.scheduled or args.cron or args.pressure:
            registration = peer('register_push', group=group, relay=relay)['message']
            incoming = op('ingest', message=registration)
            if incoming.get('custody') == 'retained':
                for _ in range(12):
                    if op('recover_replay')['recovery']['state'] == 'idle':
                        break
                else:
                    raise RuntimeError('Hosted push registration did not settle')
            require(op('readiness').get('recipientTokenCount') == 1,
                    'Hosted account did not register the signed synthetic token')
        if args.fairness:
            with subprocess.Popen([str(args.peer.resolve())], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  text=True, bufsize=1) as foreground_native:
                def foreground_peer(action, **fields):
                    foreground_native.stdin.write(json.dumps({'op':action, **fields})+'\n')
                    foreground_native.stdin.flush()
                    result = json.loads(foreground_native.stdout.readline())
                    require('error' not in result, f'Foreground native peer {action} failed')
                    return result

                foreground_sender = make_keys()
                foreground_package = foreground_peer('package')
                op('onboard', project=FOREGROUND, senderSecretHex=foreground_sender['secret'],
                   recipient=foreground_package['pubkey'], relays=[relay], operationId='foreground-onboard')
                welcome = op('create_group', project=FOREGROUND, relays=[relay], operationId='foreground-welcome',
                             publish=True, members=[{'bytesHex':foreground_package['bytesHex'],
                             'protocolProfile':'current', 'eventIdHex':secrets.token_hex(32)}])
                foreground_group = foreground_peer('join', message=relay_event(relay, welcome['messageEventId']))['group']
                op('ingest', project=FOREGROUND, message=foreground_peer('register_push', group=foreground_group, relay=relay)['message'])
                require(op('readiness',project=FOREGROUND).get('recipientTokenCount')==1,
                        'Foreground service did not register its signed token')

                def status(path, body=None):
                    for _ in range(6):
                        code, value, _ = call(origin, path, operator, body or {})
                        if code in (200, 202):
                            return value
                        if value or code not in (404, 500, 502, 503, 504):
                            break
                        time.sleep(2)
                    raise RuntimeError(f'Hosted fairness route {path} returned HTTP {code}')

                deploy('scheduled', (sender, {'pubkey':background_recipient},
                       foreground_sender, foreground_package))
                for project in ('orders', FOREGROUND):
                    require(status('/v1/diagnostics/marmot/onboard',
                        {'projectId':project, 'operationId':f'cron-onboard-{project}'}).get('connected'),
                        f'Hosted scheduler did not onboard {project}')
                print('Waiting for the real Cron trigger before queuing independent alerts', flush=True)
                for _ in range(72):
                    sample = status('/qualification-d1')
                    if len(sample['projects']) == 2:
                        break
                    time.sleep(15)
                else:
                    raise RuntimeError('Cloudflare did not acquire both project leases')

                cycles = []
                summary['fairnessCycles'] = cycles
                message_ids, push_ids = set(), set()
                for slot in (1, 2, 3):
                    initial = status('/qualification-d1')
                    owned = peer('send',group=group,text=f'background owned input {slot}')['message']
                    require(op('ingest',message=owned).get('custody') == 'retained',
                            'Background input did not enter durable custody')
                    if slot == 3:
                        require(op('ingest', message=future['commit']).get('custody')=='retained',
                                'Background enabling commit did not enter custody')
                        restart()
                    queued_by_api = status('/v1/diagnostics/test-alert', {
                        'projectId':FOREGROUND,'transport':'marmot','dispatch':'scheduled'})
                    alert_id = queued_by_api.get('alertId')
                    require(alert_id and queued_by_api.get('queued') is True,
                            'The test alert did not enter the ordinary scheduled outbox')
                    for _ in range(26):
                        sample = status('/qualification-d1')
                        row = next((row for row in sample['foreground']
                                    if row['id']==alert_id and row['state']=='relay_accepted'
                                    and row['message_state']==row['push_state']=='relay_accepted'), None)
                        if row and len(sample['projects'])==2 and all(
                                now['lease_until'] > before['lease_until']
                                for now,before in zip(sample['projects'],initial['projects'])):
                            break
                        time.sleep(5)
                    else:
                        raise RuntimeError(f'Both real scheduler leases and foreground alert {slot} did not complete')
                    evidence = op('inspect_operation',project=FOREGROUND,operationId=row['id'],
                                  senderPubkey=foreground_sender['pubkey'])
                    message_id, push_id = evidence.get('messageEventId'), evidence.get('pushEventId')
                    require(message_id == row['message_event_id'] and message_id and push_id
                            and message_id not in message_ids and push_id not in push_ids,
                            'Foreground outbox and journal did not identify a distinct exact chat and push')
                    require(len(foreground_peer('ingest',message=relay_event(relay,message_id))['chats'])==1,
                            'Foreground peer could not decrypt the alert')
                    require(foreground_peer('inspect_trigger',message=relay_event(relay,push_id))['kind']==446,
                            'Foreground push server did not unwrap the signed trigger')
                    message_ids.add(message_id)
                    push_ids.add(push_id)
                    cycles.append({'slot':slot,'attempts':row['attempt_count'],
                        'queuedAtMs':row['created_at'],
                        'acceptedAtMs':row['updated_at'],
                        'queueToAcceptanceMs':row['updated_at']-row['created_at'],
                        'queueToChatMs':row['message_updated_at']-row['created_at'],
                        'queueToPushMs':row['push_updated_at']-row['created_at'],
                        'leases':sample['projects'],'recoveryProjectRevision':revision(),
                        'foreground':True,'exactPush':True,'enablingCommitAdmitted':slot==3})
                    print(f'Independent scheduled cycle {slot} settled its observed foreground alert',flush=True)
                last_lease = next(lease['lease_until'] for lease in cycles[-1]['leases']
                                  if lease['job_name']=='marmot-sync:orders')
                for _ in range(38):
                    sample = status('/qualification-d1')
                    lease = next(row['lease_until'] for row in sample['projects']
                                 if row['job_name']=='marmot-sync:orders')
                    if lease>last_lease and op('status').get('recoveryRunnable') is False:
                        break
                    time.sleep(10)
                else:
                    raise RuntimeError('Background work did not finish through the hosted scheduler')
                final = revision()
                deploy('inspection')
                row=op('phase3_retained_rehearsal',groupIdHex=secondary_group,
                       message={'action':'fixture_message_arrival','id':future['messageId']})
                require(row['state']=='Processed' and inspect_group(secondary_group)['revision']==final,
                        'Background native input did not complete canonically before read-only inspection')
                summary['fairnessBackground']={'revision':final,'deferredDisposition':row['state'],
                    'originalOrdinal':row['ordinal'],'completionLease':lease}
                foreground_native.stdin.close()

        if args.scheduled or args.cron:
            def settle_migration_publication():
                accepted = op('reconcile', operationId=params['operationId'], publish=True)
                require(accepted.get('messageEventId') == event_id
                        and accepted.get('messagePhase') == 'relay_accepted',
                        'Migration publication did not settle with its exact original event')
                require(peer('ingest', message=relay_event(relay, event_id))['chats'] == [params['text']],
                        'Native peer could not decrypt the migrated pending publication')

            if args.compact_settled_chat:
                # Settle real native chat and push publications before starting
                # Cron. Their ordinary journal commits supply the pressure;
                # the actual scheduled handler must perform the retirement.
                settle_migration_publication()
                before = op('readiness')['storageCapacity']
                require(before['unresolvedJournal']['used'] == 0,
                        'Pressure preparation requires a settled starting journal')
                target = before['targetJournal']['limit']
                pressure = before
                history = []
                for index in range(target + 3):
                    content = f'hosted retention history {index}'
                    operation = f'alt_{uuid.uuid4()}'
                    event = op('deliver', operationId=operation, text=content, publish=True)
                    require(event.get('messagePhase') == 'relay_accepted'
                            and event.get('pushPhase') == 'relay_accepted',
                            'Pressure preparation did not settle chat and push')
                    history.append((operation, content, event['messageEventId'], event['pushEventId']))
                    pressure = op('readiness')['storageCapacity']
                    if pressure['activeJournal']['used'] == target + 3:
                        break
                require(pressure['activeJournal']['used'] == target + 3
                        and pressure['unresolvedJournal']['used'] == 0,
                        'Pressure preparation must leave retirement to Cron')
                for start in range(0, len(history), 8):
                    page = history[start:start + 8]
                    ids = {identity for _, _, chat, push in page for identity in (chat, push)}
                    published = {entry['id']:entry for entry in relay_events(relay, {'ids':sorted(ids)})}
                    require(len(ids) == len(page) * 2 and published.keys() == ids,
                            'Isolated relay did not retain the exact pressure events')
                    for _, content, chat, push in page:
                        require(peer('ingest', message=published[chat])['chats'] == [content],
                                'Pressure preparation did not preserve its native chat')
                        require(peer('inspect_trigger', message=published[push])['kind'] == 446,
                                'Pressure preparation did not preserve its signed push')
                fill = len(history)
                summary['settledChatCompaction'] = {'preparedChats':fill, 'target':target,
                    'journalBeforeCron':pressure['activeJournal']['used'],
                    'retiredBeforeCron':pressure['retiredOperations'],
                    'allocatedBeforeCron':pressure['sqliteDatabaseBytes']}
                print(f'Settled {fill} signed history chats and pushes before Cron', flush=True)
            if args.retire_mwg5_source:
                source_before = op('readiness')['storageCapacity']
                require(source_before.get('archivedMwg5SourceSealedBytes', 0) > 0
                        and source_before.get('mwg5SourceRetired') is False
                        and source_before['unresolvedJournal']['used'] == 1,
                        'Source retirement requires one exact pending migration publication')
            owned_input = peer('send', group=group, text='scheduler owned cold input')['message']
            require(op('ingest', message=owned_input).get('custody') == 'retained',
                    'Fixture needs a durable unprocessed input')
            owned_revision = revision()
            restart()
            older_wraps = {event['id'] for event in relay_events(relay, {'kinds':[1059]})}
            older_chats = {event['id'] for event in relay_events(relay, {'kinds':[445]})}
            started = time.monotonic()
            deploy('scheduled', (sender, package))

            def scheduled_request(path, body):
                for _ in range(6):
                    result = call(origin, path, operator, body)
                    if result[1] or result[0] not in (404, 500, 502, 503, 504):
                        return result
                    time.sleep(2)
                return result

            status, onboarded, _ = scheduled_request('/v1/diagnostics/marmot/onboard',
                {'projectId':'orders', 'operationId':'isolated-scheduler-onboard'})
            require(status in (200, 202) and onboarded.get('connected'),
                    f'Synthetic scheduler onboarding refused: HTTP {status}')
            measured = {'coldInputRevision':owned_revision}
            summary['cloudflareCronPilot' if args.cron else 'scheduledPilot'] = measured
            if args.cron:
                print('Waiting for Cloudflare Cron on the disposable Worker', flush=True)
            for attempt in range(1, 70 if args.cron else 5):
                if not args.cron:
                    status, result, elapsed = scheduled_request('/qualification-tick', {})
                    require(status == 200 and result.get('tickComplete'), f'Hosted schedule handler HTTP {status}')
                    measured.update({'tick':attempt, 'tickWallMs':elapsed})
                status, d1, _ = scheduled_request('/qualification-d1', {})
                require(status == 200 and d1.get('leases') in (0, 1),
                        'Could not observe the disposable D1 Marmot lease')
                if args.cron:
                    measured.update({'poll':attempt, 'elapsedSinceDeployMs':round((time.monotonic()-started)*1000)})
                    if d1['leases'] == 0:
                        time.sleep(15)
                        continue
                require(d1['leases'] == 1, 'D1 Marmot scheduler lease missing')
                new_wraps = [e for e in relay_events(relay, {'kinds':[1059]}) if e['id'] not in older_wraps]
                new_chats = [e for e in relay_events(relay, {'kinds':[445]}) if e['id'] not in older_chats]
                measured.update({'d1States':d1['states'],
                    'signedNewChatCount':len(new_chats), 'signedNewPushCount':len(new_wraps),
                    'afterSchedulerRevision':revision()})
                if new_wraps and new_chats:
                    require(d1['states'] == [{'state':'relay_accepted', 'count':1}],
                            'Scheduled outbox did not record the expected relay acceptance')
                    require(len(d1['orders']) == len(new_wraps) == len(new_chats) == 1,
                            'Scheduled outbox must identify one chat and one push')
                    row = d1['orders'][0]
                    evidence = op('inspect_operation', operationId=row['id'], senderPubkey=sender['pubkey'])
                    require(row['message_state'] == row['push_state'] == 'relay_accepted'
                            and row['message_event_id'] == evidence.get('messageEventId') == new_chats[0]['id']
                            and row['push_event_id'] == evidence.get('pushEventId') == new_wraps[0]['id'],
                            'Scheduled outbox, authenticated journal and relay evidence did not match')
                    rendered = sum(len(peer('ingest', message=e)['chats']) for e in new_chats)
                    require(rendered == 1, 'Native peer did not decrypt exactly one scheduled alert')
                    require(all(peer('inspect_trigger', message=e)['kind'] == 446 for e in new_wraps),
                            'Synthetic push server did not unwrap the scheduled push')
                    measured['nativeRenderedAlerts'] = rendered
                    measured['exactD1AndJournalDelivery'] = True
                    break
                time.sleep(15 if args.cron else 31)
            require(measured.get('nativeRenderedAlerts') == 1, 'Hosted scheduled alert did not complete')
            if args.compact_settled_chat:
                result = summary['settledChatCompaction']
                samples = result['settlementSamples'] = []
                last_lease = None
                # Count actual project service rather than Cron invocations.
                # A trigger can arrive before the prior one-minute lease expires.
                for _ in range(72):
                    code, d1, _ = scheduled_request('/qualification-d1', {})
                    require(code == 200 and len(d1['projects']) == 1,
                            'Pressure observation lost the isolated project lease')
                    lease = d1['projects'][0]['lease_until']
                    after = op('readiness')['storageCapacity']
                    if lease != last_lease:
                        last_lease = lease
                        samples.append({'leaseUntil':lease, 'revision':after['committedRevision'],
                            'active':after['activeJournal']['used'], 'unresolved':after['unresolvedJournal']['used'],
                            'retired':after['retiredOperations'], 'allocation':after['sqliteDatabaseBytes']})
                    if (after['activeJournal']['used'] <= result['target']
                            and after['unresolvedJournal']['used'] == 0):
                        break
                    if len(samples) >= 5:
                        raise RuntimeError('Five eligible project leases did not drain settled journal pressure')
                    time.sleep(5)
                else:
                    raise RuntimeError('Hosted Cron did not drain settled journal pressure')
                require(after['retiredOperations'] > result['retiredBeforeCron']
                        and after['settlementReserveDeficitBytes'] == 0,
                        'Pressure retirement did not preserve exact history and reserve')
                restart()
                reopened = op('readiness')['storageCapacity']
                require(reopened['activeGeneration'] == after['activeGeneration']
                        and reopened['retiredOperations'] == after['retiredOperations']
                        and reopened['committedRevision'] >= after['committedRevision'],
                        'Cold reopen lost the current retired authority')
                result.update({'journalAfterCron':after['activeJournal']['used'],
                    'retiredAfterCron':after['retiredOperations'],
                    'allocatedAfterCron':after['sqliteDatabaseBytes'],
                    'settlementReserveBytes':after['settlementReserveBytes'],
                    'coldReopenRevision':reopened['committedRevision']})
                # The existing authenticated pressure cursor may start away
                # from the earliest admission. Verify the bounded fixture's
                # exact identities instead of inferring the chosen records.
                verified = 0
                for operation, _, chat, _ in history:
                    evidence = op('inspect_operation', operationId=operation)
                    require(evidence.get('admission') == 'admitted'
                            and evidence.get('messageEventId') == chat,
                            'Cold storage did not preserve an exact pressure operation')
                    if evidence.get('evidence') == 'retired':
                        verified += 1
                require(verified > 0, 'No signed pressure chat could be verified as retired after cold reopen')
                result['exactRetiredIdentitiesOnColdReopen'] = verified
            if args.retire_mwg5_source:
                # The isolated preparation has no D1 outbox owner. Confirm the
                # lease preserved it and the archive, then settle the exact
                # event through the ordinary publication path.
                blocked = op('readiness')['storageCapacity']
                require(blocked.get('mwg5SourceRetired') is False
                        and blocked['retentionPolicy']['retireMwg5Source'] is True
                        and blocked['unresolvedJournal']['used'] == 1,
                        'The first scheduled delivery did not preserve the unrelated pending publication')
                settle_migration_publication()
                summary['mwg5SourceRetirement'] = {
                    'blockedRevision':blocked['committedRevision'],
                    'blockedUnresolvedPublications':blocked['unresolvedJournal']['used'],
                    'exactPendingPublicationSettled':True,
                }
                for _ in range(26):
                    after = op('readiness')['storageCapacity']
                    if after.get('mwg5SourceRetired') is True:
                        break
                    time.sleep(5)
                else:
                    raise RuntimeError('Hosted Cron did not retire the qualified inactive MWG5 source')
                require(after.get('archivedMwg5SourceSealedBytes') == 0
                        and after.get('settlementReserveDeficitBytes') == 0
                        and after['unresolvedJournal']['used'] == 0,
                        'Archive retirement left an unexpected settlement obligation')
                restart()
                reopened = op('readiness')['storageCapacity']
                require(reopened.get('mwg5SourceRetired') is True
                        and reopened['activeGeneration'] == after['activeGeneration']
                        and reopened['committedRevision'] >= after['committedRevision'],
                        'Cold reopen lost the current authority or retirement evidence')
                summary['mwg5SourceRetirement'].update({
                    'before': {key:source_before.get(key) for key in
                        ('committedRevision', 'sqliteDatabaseBytes', 'archivedMwg5SourceSealedBytes')},
                    'after': {key:after.get(key) for key in
                        ('committedRevision', 'sqliteDatabaseBytes', 'archivedMwg5SourceSealedBytes',
                         'settlementReserveBytes', 'settlementReserveDeficitBytes')},
                    'coldReopenRevision': reopened['committedRevision'],
                })

        if args.rollback:
            deploy('incompatible')
            refusal=op('readiness',expected=400)
            require(refusal.get('failure') or refusal.get('error'), 'Hosted old reader refusal lacked structured authority evidence')
            summary['incompatibleReaderRefusal']=(refusal.get('failure') or {}).get('code') or refusal.get('error')
            deploy('compatible')
            require(revision()==promoted['revision'],'Separate compatible reader did not reopen latest authority')
            retry=op('send',**params)
            require(retry['messageEventId']==event_id,'Hosted compatible retry changed the committed event')
            accepted=op('send',publish=True,**params)
            require(accepted.get('messagePhase')=='relay_accepted' and accepted.get('messageEventId')==event_id,'Hosted distinct reader could not settle the exact event')
            require(peer('ingest',message=relay_event(relay,event_id))['chats']==['exact hosted pending chat'],'Native peer could not decrypt the settled hosted chat')
            after=peer('send',group=group,text='after hosted code replacement')['message']
            incoming=op('ingest',message=after)
            require(incoming.get('custody')=='retained' or incoming.get('chats')==['after hosted code replacement'],'Hosted compatible reader refused native ingress')
            if incoming.get('custody')=='retained':
                received=0
                for _ in range(12):
                    recovery=op('recover_replay')['recovery']
                    received+=recovery.get('chats',0)
                    if recovery['state']=='idle': break
                require(received==1,'Hosted recovery did not settle the exact new chat')
            summary.update({'finalRevision':revision(),'incompatibleRefused':True,'exactRollbackSettlement':True,
                'nativePeerAfterRollback':True,'stagingResumedAfterColdRestart':True})
        if args.capacity_profile:
            original = op('reconcile', operationId='hosted-pending', publish=True)
            require(original['messageEventId']==event_id and original['messagePhase']=='relay_accepted'
                    and original['pushPhase']=='relay_accepted', 'Baseline pending publication did not settle')
            require(peer('ingest',message=relay_event(relay,event_id))['chats']==['exact hosted pending chat'],
                    'Original exact chat changed before the capacity trial')
            before=revision()
            deploy('capacity-raise', capacity_account=sender['pubkey'])
            plan={'action':'raise_admission_budget', 'source':'MWIL','target':'MWIL','project':args.project,
                  'accountHex':sender['pubkey'],'expectedGeneration':1,'expectedRevision':before,
                  'expectedAdmissionBudgetBytes':27_500_000,'approvalId':'isolated-phase4-capacity'}
            code, raised, _=call(origin,'/qualification-activation',operator,plan,grant)
            require(code==200 and raised.get('revision')==before+1
                    and raised.get('admissionBudgetBytes')==args.capacity_bytes,
                    f'Fenced capacity raise failed: HTTP {code}, {raised.get("error")}')
            code, _, _=call(origin,'/qualification-activation',operator,plan,grant)
            require(code==409 and revision()==before+1, 'Replayed capacity raise changed authority')
            count=0
            initial=op('readiness')['storageCapacity']['sqliteDatabaseBytes']
            allocated=initial
            if args.capacity_profile=='near':
                seed_revision=revision()
                deploy('capacity-seed')
                target = args.capacity_bytes - 24_200_000
                checkpoints = iter((500_000_000, 850_000_000) if args.capacity_bytes == 1_000_000_000 else ())
                checkpoint = next(checkpoints, None)
                density_samples = []
                max_facts = CAPACITY_DENSITY_FACT_LIMIT[args.capacity_bytes]
                while allocated < target and count < max_facts:
                    density=op('phase2a_history', text='qualify_insert',
                               message={'index':count,'records':128,'archive':count % 512 == 0})
                    allocated=density['databaseBytes']
                    count+=128
                    if checkpoint is not None and allocated >= checkpoint:
                        proof = op('phase2a_history', text='qualify_lookup', message={'index':count//2})
                        require(proof.get('present'), 'Density checkpoint lost exact history membership')
                        density_samples.append({'allocation':allocated, 'facts':count, 'lookupTrace':proof.get('trace')})
                        (out/'density-checkpoints.json').write_text(json.dumps(density_samples, indent=2)+'\n')
                        checkpoint = next(checkpoints, None)
                require(target <= allocated <= target + 8_200_000, 'Unexpected synthetic density allocation')
                summary['densityCheckpoints'] = density_samples
                for index in (0, count//2, count-1, count):
                    proof=op('phase2a_history',text='qualify_lookup',message={'index':index})
                    require(proof.get('present')==(index!=count), 'Large history membership was incorrect')
                deploy('writer')
                current=op('readiness')['storageCapacity']
                require(current['committedRevision']==seed_revision+count//128
                        and current['sqliteDatabaseBytes']==allocated,
                        'Intended reader changed authority or allocation on cold reopen')
            summary['capacityTrial']={'profile':args.capacity_profile, 'initialAllocation':initial,
                   'syntheticFacts':count,'densityAllocation':allocated,'raisedRevision':before+1,
                   'admissionBudgetBytes':raised['admissionBudgetBytes']}
        if args.pressure:
            requests=[]
            denied=None
            pressure_input = None
            for i in range(20 if args.capacity_profile else 10):
                params={'groupIdHex':group,'operationId':f'pressure-{i}','text':f'hosted pressure alert {i}'}
                before=revision()
                code,data,_=call(origin,'/qualification',operator,{'op':'send',**params})
                if code == 400:
                    failure = (data.get('failure') or {}).get('code')
                    require(failure == 'storage_capacity_exhausted',
                        f'Elective admission failed outside the settlement budget check: {failure}')
                    denied=params
                    require(revision()==before,'Denied elective admission changed authoritative revision')
                    before_events=relay_events(relay,{'kinds':[445]})
                    refused=op('send',expected=400,publish=True,**params)
                    require((refused.get('failure') or {}).get('code')=='storage_capacity_exhausted',
                        'Publication path did not enforce the same settlement budget')
                    require(relay_events(relay,{'kinds':[445]})==before_events,'Denied elective work reached the relay')
                    require(revision()==before,'Denied hosted publication changed authoritative revision')
                    break
                require(code==200 and data.get('messageEventId'),f'Hosted pressure preparation returned HTTP {code}')
                requests.append((params,data['messageEventId']))
            require(denied is not None and len(requests)>=2,'Pressure envelope did not exercise simultaneous publication debt')
            capacity_fields = ('sqliteDatabaseBytes', 'settlementReserveBytes', 'remainingElectiveBytes',
                'settlementReserveDeficitBytes', 'unresolvedJournal')
            def capacity():
                current = op('readiness')['storageCapacity']
                return {field:current.get(field) for field in capacity_fields}
            pressure = {'refusedBeforeRelay':True, 'statePreservedOnRefusal':True,
                'peak':capacity(), 'alreadyAdmittedChatsPublished':0, 'alreadyAdmittedPushSettled':0}
            summary['pressure'] = pressure
            if args.capacity_bytes == 1_000_000_000 and args.capacity_profile == 'near':
                # Raw custody deliberately wakes native recovery. Own the input
                # after measuring the byte refusal so the epoch guard cannot
                # obscure which admission check refused the new publication.
                pressure_input = peer('send', group=group, text='owned native input during capacity pressure')['message']
                require(op('ingest', message=pressure_input).get('custody') == 'retained',
                        'Native input was not owned with pressure debts outstanding')
            before_reopen = capacity()
            restart()
            pressure['coldRestart'] = True
            if args.capacity_profile:
                expected = (3,4) if args.capacity_profile=='near' else (18,19)
                if args.capacity_bytes == 1_000_000_000 and args.capacity_profile == 'low':
                    expected = (19,)
                    require(pressure['peak']['remainingElectiveBytes'] > 800_000_000,
                            '1 GB low-allocation refusal did not isolate the elective debt limit')
                require(len(requests) in expected, 'Capacity trial did not reach the characterized debt boundary')
                before_rollback = revision()
                deploy('compatible')
                require(revision()==before_rollback and capacity()==before_reopen,
                        'Rollback reader changed the outstanding capacity obligations')
                pressure['rollbackReopenedWithDebt']=True
                if pressure_input is not None:
                    recovered = 0
                    for _ in range(12):
                        step = op('recover_replay')['recovery']
                        recovered += step.get('chats', 0)
                        if step['state'] == 'idle':
                            break
                    require(step['state'] == 'idle' and recovered == 1
                            and op('ingest', message=pressure_input).get('custody') == 'canonical'
                            and capacity()['unresolvedJournal'] == pressure['peak']['unresolvedJournal'],
                            'Already-owned native work did not settle with publication debt outstanding')
                    pressure['nativeRecoveryWithOutstandingDebt'] = True
                if args.capacity_bytes == 1_000_000_000:
                    before_refusal = revision()
                    refused = op('send', expected=400, publish=True, **denied)
                    require((refused.get('failure') or {}).get('code')=='storage_capacity_exhausted'
                            and revision()==before_refusal and relay_events(relay, {'kinds':[445]})==before_events,
                            'Rollback reader did not preserve the admission boundary')
                    pressure['rollbackPreservedAdmissionBoundary']=True
                    if args.capacity_profile == 'low':
                        key_package = op('key_package', relays=[relay])
                        key_event = key_package.get('event', {}).get('id')
                        required = capacity()
                        require(isinstance(key_event, str)
                                and required['unresolvedJournal']['used'] == len(requests) + 1
                                and required['settlementReserveBytes'] == 3_808_192 + (len(requests) + 1) * 4_761_530
                                and required['settlementReserveDeficitBytes'] == 0,
                                'Mandatory KeyPackage publication did not retain its reserve above the elective threshold')
                        exact = op('key_package', relays=[relay], publish=True)
                        require(exact.get('event', {}).get('id') == key_event
                                and relay_event(relay, key_event)['kind'] == 30443
                                and capacity()['unresolvedJournal']['used'] == len(requests),
                                'Mandatory KeyPackage did not settle the exact prepared event')
                        pressure['mandatoryKeyPackageAtElectiveBoundary'] = {
                            'settled': True, 'peakDebt': required['unresolvedJournal']['used'],
                            'peakReserve': required['settlementReserveBytes'],
                        }
            wraps_before = {event['id'] for event in relay_events(relay, {'kinds':[1059]})}
            verified = set()

            def verify_push(result):
                event_id = result.get('pushEventId')
                require(isinstance(event_id, str) and re.fullmatch(r'[0-9a-f]{64}', event_id),
                    'Missing exact signed push identity')
                require(event_id not in wraps_before | verified, 'Push reused an unrelated event identity')
                require(peer('inspect_trigger', message=relay_event(relay, event_id))['kind'] == 446,
                    'Synthetic push server could not unwrap the signed kind 446 trigger')
                verified.add(event_id)

            for params,event in requests:
                settled=op('reconcile', operationId=params['operationId'], publish=True)
                require(settled['messageEventId']==event and settled['messagePhase']=='relay_accepted',
                    'Already-admitted chat did not publish exactly under pressure')
                pressure['alreadyAdmittedChatsPublished'] += 1
                require(settled['pushPhase']=='relay_accepted','Admitted push did not settle on the isolated relay')
                verify_push(settled)
                pressure['alreadyAdmittedPushSettled'] += 1
                pressure.setdefault('afterEachSettlement', []).append(capacity())
                require(peer('ingest',message=relay_event(relay,event))['chats']==[params['text']],
                    'Native peer could not decrypt the settled pressure publication')
            pressure['afterSettlement'] = capacity()
            if args.capacity_profile:
                require(pressure['afterSettlement']['unresolvedJournal']['used']==0
                        and pressure['afterSettlement']['settlementReserveBytes']==3_808_192
                        and pressure['afterSettlement']['settlementReserveDeficitBytes']==0,
                        'Rollback reader left pressure obligations unsettled')
                pressure['rollbackSettledWithDebt']=True
                final_compatible=revision()
                deploy('writer')
                require(revision()==final_compatible, 'Writer did not reopen latest rollback state')
                peer_input=peer('send',group=group,text='peer after hosted pressure settlement')['message']
                require(op('ingest',message=peer_input).get('custody')=='retained', 'Pending peer input lost custody')
                restart()
                recovered=0
                for _ in range(12):
                    step=op('recover_replay')['recovery']
                    recovered+=step.get('chats',0)
                    if step['state']=='idle':
                        break
                require(step['state']=='idle' and recovered==1,'Cold native recovery failed after settlement')
                pressure['nativeRecoveryAfterRollback']=True
            resumed=op('deliver', operationId=denied['operationId'], text=denied['text'], publish=True)
            require(resumed.get('messagePhase')=='relay_accepted','Previously denied work did not resume after settlement')
            require(peer('ingest',message=relay_event(relay,resumed['messageEventId']))['chats']==[denied['text']],
                'Native peer could not decrypt the resumed elective publication')
            require(resumed['pushPhase']=='relay_accepted','Resumed work did not settle its push')
            verify_push(resumed)
            wraps_after = {event['id'] for event in relay_events(relay, {'kinds':[1059]})}
            require(wraps_after == wraps_before | verified, 'Unexpected change to signed synthetic triggers')
            pressure.update({'electiveResumed':True, 'verifiedSignedPushTriggers':len(verified),
                'afterResumedDelivery':capacity()})
            print('Hosted admission pressure and exact settlement passed',flush=True)
        if args.capacity_cron:
            target=op('readiness')['storageCapacity']['targetJournal']['limit']
            for index in range(target+3):
                current=op('readiness')['storageCapacity']
                if current['activeJournal']['used'] == target+3:
                    break
                settled=op('deliver', operationId=f'alt_{uuid.uuid4()}', text=f'capacity retirement {index}', publish=True)
                require(settled['messagePhase']==settled['pushPhase']=='relay_accepted',
                        'Ordinary high-allocation preparation did not settle')
                require(peer('ingest', message=relay_event(relay, settled['messageEventId']))['chats']
                        == [f'capacity retirement {index}'], 'High-allocation history chat changed')
            else:
                raise RuntimeError('High-allocation account did not reach retirement pressure')
            require(current['unresolvedJournal']['used']==0, 'Pre-Cron retirement fixture still has outstanding debt')
            with subprocess.Popen([str(args.peer.resolve())],stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE,text=True,bufsize=1) as foreground_native:
                def other_peer(action, **fields):
                    foreground_native.stdin.write(json.dumps({'op':action, **fields})+'\n')
                    foreground_native.stdin.flush()
                    result=json.loads(foreground_native.stdout.readline())
                    require('error' not in result, 'Independent native peer operation failed')
                    return result

                other=make_keys()
                other_package=other_peer('package')
                op('onboard',project=FOREGROUND,senderSecretHex=other['secret'],recipient=other_package['pubkey'],
                   relays=[relay],operationId='capacity-foreground')
                welcome=op('create_group',project=FOREGROUND,operationId='capacity-foreground-welcome',
                           relays=[relay],publish=True,members=[{'bytesHex':other_package['bytesHex'],
                           'protocolProfile':'current','eventIdHex':secrets.token_hex(32)}])
                other_group=other_peer('join',message=relay_event(relay,welcome['messageEventId']))['group']
                op('ingest',project=FOREGROUND,message=other_peer('register_push',group=other_group,relay=relay)['message'])
                deploy('scheduled',(sender,package,other,other_package))
                def scheduled_request(path, body):
                    for _ in range(6):
                        code,result,_=call(origin,path,operator,body)
                        if result or code not in (404,500,502,503,504):
                            return code,result
                        time.sleep(2)
                    return code,result

                for project in (args.project,FOREGROUND):
                    code,result=scheduled_request('/v1/diagnostics/marmot/onboard',
                                                  {'projectId':project,'operationId':f'cron-onboard-{project}'})
                    require(code in (200,202) and result.get('connected'),
                            f'Scheduler onboarding failed for {project}: HTTP {code}, {result.get("error")}')
                pending=peer('send',group=group,text='scheduler owned input at high allocation')['message']
                require(op('ingest',message=pending).get('custody')=='retained', 'Native custody missing')
                restart()
                alerts={}
                for project in (args.project,FOREGROUND):
                    code,result=scheduled_request('/v1/diagnostics/test-alert',
                                                  {'projectId':project,'transport':'marmot','dispatch':'scheduled'})
                    require(code in (200,202) and result.get('queued'), 'Ordinary scheduler enqueue failed')
                    alerts[project]=result['alertId']
                print('Waiting for real Cron with two queued projects at high allocation',flush=True)
                scheduled_deadline=time.monotonic()+18*60
                while time.monotonic() < scheduled_deadline:
                    try:
                        code,state,_=call(origin,'/qualification-d1',operator,{})
                    except RuntimeError as error:
                        if str(error) != 'HTTPS request failed with curl exit 28':
                            raise
                        code,state=504,{}
                    if code==200 and len(state.get('projects',[]))==2:
                        rows={row['id']:row for row in state['orders']+state['foreground']}
                        sample = state.get('capacity') or {}
                        observed_capacity = (args.capacity_bytes != 1_000_000_000 or
                            (sample.get('fresh') == 1 and sample.get('comparableDays', 0) >= 1
                             and sample.get('admissionLimit') == args.capacity_bytes))
                        if observed_capacity and all(rows.get(alert,{}).get('message_state')=='relay_accepted'
                               and rows[alert].get('push_state')=='relay_accepted' for alert in alerts.values()):
                            break
                    time.sleep(10)
                else:
                    raise RuntimeError('Hosted scheduled delivery or capacity observation did not complete')
                for project,receiver in ((args.project,peer),(FOREGROUND,other_peer)):
                    alert=alerts[project]
                    settled=op('inspect_operation',project=project,operationId=alert)
                    require(settled['messageEventId']==rows[alert]['message_event_id']
                            and settled['pushEventId']==rows[alert]['push_event_id']
                            and receiver('ingest',message=relay_event(relay,settled['messageEventId']))['chats'],
                            'Ordinary scheduled recipient did not accept its exact chat')
                    require(receiver('inspect_trigger',message=relay_event(relay,settled['pushEventId']))['kind']==446,
                            'Ordinary scheduled recipient did not verify its signed push')
                require(op('ingest',message=pending).get('custody')=='canonical', 'Scheduled recovery left native input pending')
                settled=op('readiness')['storageCapacity']
                require(settled['retiredOperations']>current['retiredOperations']
                        and settled['settlementReserveBytes']==3_808_192
                        and settled['unresolvedJournal']['used']==0
                        and settled['settlementReserveDeficitBytes']==0, 'Retirement or reserve verification failed')
                summary['capacityCron']={'allocation':settled['sqliteDatabaseBytes'],
                    'retiredOperationsBefore':current['retiredOperations'],'retiredOperationsAfter':settled['retiredOperations'],
                    'projectsWithLease':2,'scheduledChatsAndPushes':2,'coldNativeRecovered':True,
                    'dailyCapacitySample':sample}
        native.stdin.close()


def diagnostic_release_manifest(archive):
    # Tar headers can differ between clean builds. Bind the full set of
    # deployed file names and bytes independently of packaging metadata.
    with tarfile.open(archive) as bundle:
        entries = [(member.name, hashlib.sha256(bundle.extractfile(member).read()).hexdigest())
                   for member in bundle if member.isfile()]
    return hashlib.sha256(json.dumps(sorted(entries), separators=(',',':')).encode()).hexdigest()


def release_identity(args, archive_hash):
    if args.ci_source or args.ci_archive_sha256 or args.local_source or args.local_archive_sha256:
        require(not ((args.ci_source or args.ci_archive_sha256) and (args.local_source or args.local_archive_sha256)),
                'Provide a single CI or locally built release identity')
        source = args.ci_source or args.local_source
        checksum = args.ci_archive_sha256 or args.local_archive_sha256
        require(re.fullmatch(r'[a-f0-9]{40}', source or '') and archive_hash == checksum,
                'Provide the exact release source revision and archive SHA-256 together')
        with tarfile.open(args.archive) as bundle:
            manifest = bundle.extractfile(READER_BUILD).read().decode().splitlines()
            require({f'watchdog_source={source}', 'profile=marmot-compatible-reader',
                     'mdk=ca52a04718628f08ed76b777df9c444594074182',
                     'openmls=6100df3fb1d8c3eeab53e349fcbd621f98c44fe2'}.issubset(manifest),
                    'Release source or reader profile differs from the intended build')
            writer, monitor = (hashlib.sha256(bundle.extractfile(name).read()).hexdigest()
                               for name in (WRITER_WASM, MONITOR_WASM))
        return source, writer, monitor
    if archive_hash==ARCHIVE_HASH:
        require(not args.dense,'Dense qualification needs the reviewed yield diagnostic')
        return None, WASM_HASH, None
    require(diagnostic_release_manifest(args.archive)==DIAGNOSTIC_CONTENT,
            'Unknown intended diagnostic release contents')
    return DIAGNOSTIC_SOURCE, DIAGNOSTIC_WASM, DIAGNOSTIC_MONITOR_WASM


def main(args):
    os.umask(0o077)
    require(re.fullmatch(r'[a-f0-9]{32}', ACCOUNT_ID), 'Select the authorized qualification account explicitly.')
    require(not args.retire_mwg5_source or args.cron,
            'Source retirement qualification requires a real disposable Cron schedule')
    require(not args.compact_settled_chat or args.cron,
            'Compaction qualification requires a real disposable Cron schedule')
    require(not (args.compact_settled_chat and args.retire_mwg5_source),
            'Qualify the two maintenance policies in separate disposable accounts')
    require(not args.capacity_cron or args.capacity_profile=='near',
            'Capacity Cron qualification requires the high-allocation profile')
    require(not args.capacity_profile or args.pressure,
            'Capacity qualification reuses isolated pressure mode')
    require((args.capacity_seed_worker is not None)==(args.capacity_profile=='near'),
            'Only high-allocation capacity qualification requires a synthetic seed build')
    credentials()
    archive_hash = digest(args.archive)
    writer_source, writer_hash, monitor_hash = release_identity(args, archive_hash)
    require(args.peer.is_file(),'Run the official SQLite peer build first')
    versions = tool_versions()
    args.project = ('phase4-capacity-density' if args.capacity_profile else
                    ('orders' if args.scheduled or args.cron or args.fairness or args.dense else PROJECT))
    args.rollback = not (args.pressure or args.scheduled or args.cron or args.near_profile or args.combined or args.fairness or args.combined_pressure or args.dense)
    readers = {'compatible': args.compatible, 'incompatible': args.incompatible}
    reader_files = ('index.js', 'index_bg.wasm', 'worker/shim.mjs')
    inspection = args.dense or args.fairness
    if inspection:
        require(args.inspection_worker and args.inspection_worker.is_dir(),
                'This case requires the separate selected read-only observation build')
        readers['inspection'] = args.inspection_worker
        inspection_source = (args.inspection_worker/'source-revision').read_text().strip()
        require(re.fullmatch(r'[a-f0-9]{40}', inspection_source), 'Invalid inspection source revision')
        receipt = {file:checksum for checksum,file in (row.split() for row in
            (args.inspection_worker/'SHA256SUMS').read_text().splitlines())}
        require(set(receipt)==set(reader_files) and all(digest(args.inspection_worker/file)==checksum
                for file,checksum in receipt.items()), 'Unexpected read-only observation build')
    if args.capacity_profile:
        compatible_digests = {
            'index_bg.wasm':'22e9fefbab161a12025b3607c96e9ef3a86945bb1537f842e4664a0c8c53fb21',
            'index.js':'3c5bfbd81459c0b8abad21192e485185edb7203b3603d1725bb004a0afa71a8e',
            'worker/shim.mjs':READER_SHIM_HASH,
        }
        if args.capacity_bytes == 1_000_000_000:
            manifest = (args.compatible/'reader-build.txt').read_text().splitlines()
            require(re.fullmatch(r'[a-f0-9]{40}', args.capacity_rollback_source or '')
                    and args.capacity_rollback_source != writer_source
                    and f'watchdog_source={args.capacity_rollback_source}' in manifest
                    and 'profile=marmot-compatible-reader' in manifest,
                    'The rollback artifact needs a verified distinct compatible reader source')
            artifact_wasm = digest(args.compatible/'index_bg.wasm')
            require(artifact_wasm == args.capacity_rollback_sha256 and artifact_wasm != writer_hash
                    and all(f'{digest(args.compatible/file)}  {file}' in manifest for file in reader_files),
                    'The rollback artifact and its deployable components must match the pinned build')
        else:
            require(all(digest(args.compatible/file)==checksum for file,checksum in compatible_digests.items()),
                    '96 MB qualification requires the recorded deployed compatible reader')
        if args.capacity_seed_worker:
            readers['capacity-seed']=args.capacity_seed_worker
            receipt={file:checksum for checksum,file in (row.split() for row in
                     (args.capacity_seed_worker/'SHA256SUMS').read_text().splitlines())}
            require(set(receipt)==set(reader_files) and all(digest(args.capacity_seed_worker/file)==checksum
                    for file,checksum in receipt.items()), 'Unexpected synthetic seed executable')
    for role, reader in (readers.items() if args.rollback else []):
        require(digest(reader/'index_bg.wasm')==READER_HASHES[role],f'Unexpected {role} reader WASM')
        require(digest(reader/'index.js')==READER_GLUE_HASHES[role],f'Unexpected {role} reader adapter')
        require(digest(reader/'worker/shim.mjs')==READER_SHIM_HASH,f'Unexpected {role} reader shim')
    name='marmot-qualification-'+secrets.token_hex(5)
    relay_name='marmot-qualification-'+secrets.token_hex(5)
    args.evidence.mkdir(exist_ok=True, parents=True, mode=0o700)
    out=args.evidence/name
    out.mkdir()
    worker_path=f'/workers/scripts/{name}'
    relay_path=f'/workers/scripts/{relay_name}'
    for actor in (worker_path,relay_path):
        require(request(PREFIX+actor)[0]==404,'Disposable Worker name is not confirmed unused')
    subdomain=api('/workers/subdomain')['subdomain']
    require(re.fullmatch(r'[a-z0-9-]+',subdomain),'Unexpected Workers subdomain')
    origin=f'https://{name}.{subdomain}.workers.dev'
    secret_path=secrets.token_hex(24)
    relay=f'wss://{relay_name}.{subdomain}.workers.dev/{secret_path}'
    operator,grant=secrets.token_hex(32),secrets.token_hex(32)
    summary={'worker':name,'relayWorker':relay_name,'writerWasmSha256':writer_hash,'writerArchiveSha256':archive_hash,'writerArtifactOrigin':'local' if args.local_source else 'ci','readers':READER_HASHES,
        'nativePeerSha256':digest(args.peer), 'toolVersions':versions}
    if not args.rollback:
        summary.pop('readers')
    if inspection:
        summary['inspectionOnly']={'source':inspection_source,'sha256':receipt}
    worker_attempted=relay_attempted=False
    database_id=None
    with tempfile.TemporaryDirectory(prefix='watchdog-hosted-migration-') as scratch:
        work=Path(scratch)
        tails=[]
        try:
            unpack(args.archive, work, writer_hash)
            if writer_source:
                require(f'watchdog_source={writer_source}' in (work/READER_BUILD).read_text().splitlines(),
                        'Unexpected intended release source')
                require(digest(work/MONITOR_WASM)==monitor_hash, 'Unexpected intended release scheduler')
                summary.update({'writerSource':writer_source,'monitorWasmSha256':monitor_hash})
            reader_roles = ('compatible','incompatible') if args.rollback else ()
            if inspection:
                reader_roles = ('inspection',)
            if args.capacity_profile:
                reader_roles = ('compatible','capacity-seed') if args.capacity_seed_worker else ('compatible',)
                summary['capacityReaders'] = {
                    role:{file:digest(readers[role]/file) for file in reader_files} for role in reader_roles}
            for role in reader_roles:
                reader = readers[role]
                (work/role).mkdir()
                for file in reader_files:
                    (work/role/Path(file).parent).mkdir(exist_ok=True,parents=True)
                    shutil.copy2(reader/file,work/role/file)
            replay=work/'fixture-relay'
            replay.mkdir()
            shutil.copyfile(Path(__file__).with_name('hosted-fixture-relay.mjs'), replay/'relay.mjs')
            (replay/'wrangler.toml').write_text(relay_config(relay_name))
            (replay/'secrets.json').write_text(json.dumps({'FIXTURE_RELAY_PATH':secret_path}))
            relay_attempted=True
            deploy_command(replay,out/'relay-deploy.log','deploy','--config','wrangler.toml','--secrets-file','secrets.json')
            db=api('/d1/database','POST',{'name':name},expected=(200,201))
            require(db['name']==name and re.fullmatch(r'[0-9a-f-]{36}',db['uuid']),'D1 identity mismatch')
            database_id=db['uuid']
            (out/'resource-identities.json').write_text(json.dumps({'worker':name,'relayWorker':relay_name,'database':database_id})+'\n')
            (work/'wrangler.toml').write_text(worker_config(name,database_id,relay))
            (work/'secrets.json').write_text(json.dumps({'OPERATOR_TOKEN':operator,'MARMOT_OPERATOR_TOKEN':operator,
                'MARMOT_STORAGE_KEY':secrets.token_hex(32), 'MARMOT_PERSISTENCE_ACTIVATION_GRANT':json.dumps({
                'token':grant,'project':args.project,'budget':27_500_000,'mayStageOrPromote':True})}))
            deploy_command(work,out/'migrations.log','d1','migrations','apply',name,'--remote','--config','wrangler.toml')
            def deploy(role, synthetic_catalog=None, capacity_account=None):
                nonlocal worker_attempted
                if args.capacity_profile and role in ('writer','capacity-raise','capacity-seed','compatible'):
                    config=worker_config(name,database_id,relay)
                    if role=='capacity-seed':
                        config=config.replace('MARMOT_ALLOW_LOOPBACK = "0"', 'MARMOT_ALLOW_LOOPBACK = "1"')
                    (work/'wrangler.toml').write_text(config)
                    if capacity_account:
                        settings=json.loads((work/'secrets.json').read_text())
                        settings['MARMOT_PERSISTENCE_ACTIVATION_GRANT']=json.dumps({
                            'token':grant,'project':args.project,'budget':args.capacity_bytes,
                            'budgetAccountHex':capacity_account,'mayRaiseAdmissionBudget':True})
                        (work/'secrets.json').write_text(json.dumps(settings))
                if synthetic_catalog:
                    sender, package, *foreground = synthetic_catalog
                    catalog = json.loads(tracked('examples/orders/catalog.json'))
                    catalog['projects'][0]['id'] = args.project
                    for item in catalog['monitors']:
                        item['project'] = args.project
                    catalog['monitors'][0]['http']['path'] = '/qualification-synthetic-monitor'
                    config = worker_config(name, database_id, relay)
                    config = config.replace('WATCHDOG_ENABLED = "false"', 'WATCHDOG_ENABLED = "true"')
                    config = config.replace('ALERTS_ENABLED = "false"', 'ALERTS_ENABLED = "true"')
                    monitor = 'https://' + urlsplit(relay).netloc
                    flags = dict(ENABLE_MARMOT='true', ENABLE_ORDERS_API='true',
                                 WATCHDOG_CATALOG=json.dumps(catalog), MARMOT_BOOTSTRAP_RELAYS=relay,
                                 ORDERS_READY_URL=monitor, FAILURE_THRESHOLD='1')
                    if foreground:
                        catalog['projects'].append({'id':FOREGROUND,'name':'Synthetic foreground',
                            'senderSecret':'QUALIFICATION_FOREGROUND_NSEC'})
                        flags['ENABLE_ORDERS_API']='false'
                        flags['WATCHDOG_CATALOG']=json.dumps(catalog)
                    if args.retire_mwg5_source:
                        flags['MARMOT_RETIRE_MWG5_SOURCE_PROJECTS'] = args.project
                    if args.compact_settled_chat or args.capacity_cron:
                        flags['MARMOT_COMPACT_SETTLED_CHAT_PROJECTS'] = args.project
                    if args.cron or args.fairness or args.dense or args.capacity_cron:
                        flags['QUALIFICATION_CRON'] = 'true'
                        config += '\n[triggers]\ncrons = ["* * * * *"]\n'
                    else:
                        flags['MARMOT_SYNC_SECONDS'] = '30'
                    config = config.replace('[vars]\n', '[vars]\n' + ''.join(
                        f'{key} = {json.dumps(value)}\n' for key, value in flags.items()), 1)
                    (work / 'wrangler.toml').write_text(config)
                    settings = json.loads((work / 'secrets.json').read_text())
                    settings['ORDERS_BOT_NSEC'] = sender['secret']
                    recipients = {args.project:package['pubkey']}
                    if foreground:
                        settings['QUALIFICATION_FOREGROUND_NSEC'] = foreground[0]['secret']
                        recipients[FOREGROUND] = foreground[1]['pubkey']
                    settings['PROJECT_RECIPIENTS'] = json.dumps(recipients)
                    (work / 'secrets.json').write_text(json.dumps(settings))
                if role == 'inspection':
                    config = worker_config(name,database_id,relay).replace('MARMOT_ALLOW_LOOPBACK = "0"',
                                                                          'MARMOT_ALLOW_LOOPBACK = "1"')
                    (work/'wrangler.toml').write_text(config + '\n[triggers]\ncrons = []\n')
                (work/'qualification.mjs').write_text(entry(role, args.project, args.capacity_bytes))
                worker_attempted=True
                previous = len(list(out.glob(f'{role}-deploy*.log')))
                deploy_log = out/(role+'-deploy.log' if not previous else f'{role}-deploy-{previous+1}.log')
                deploy_command(work,deploy_log,'deploy','--config','wrangler.toml','--secrets-file','secrets.json',
                    '--durable-objects-code-update-mode','immediate')
                wait_for_role(origin,role,operator)
                if role != 'writer':
                    code, response, _ = call(origin,'/qualification-restart',operator,{})
                    require(code == 200 and response.get('restartRequested'),'Could not restart the hosted object during code replacement')
                for _ in range(20):
                    code, response, _ = call(origin,'/qualification-object-version',operator,{})
                    if code == 200 and response.get('role') == role:
                        break
                    time.sleep(2)
                else:
                    raise RuntimeError(f'Durable Object did not load the {role} code')
                print(f'Isolated {role} deployed and active inside the Durable Object',flush=True)
            deploy('writer')
            tails.append(tail(work,name,work/'tail.json'))
            exercise(args, deploy, origin, relay, operator, grant, summary, out)
        finally:
            for process in tails:
                if process.poll() is None:
                    os.killpg(process.pid,signal.SIGINT)
                    try: process.wait(timeout=6)
                    except subprocess.TimeoutExpired:
                        os.killpg(process.pid,signal.SIGTERM)
                        process.wait(timeout=6)
            summary['timing']=tail_summary(work/'tail.json')
            if args.compact_settled_chat and 'settledChatCompaction' in summary:
                summary['settledChatCompaction']['loggedOmittedBytes'] = sum(
                    item['omittedRetiredPreparationBytes'] or 0
                    for item in summary['timing'].get('retention', [])
                    if item['projectId'] == args.project)
            if args.capacity_cron and 'capacityCron' in summary:
                summary['capacityCron']['loggedOmittedBytes']=sum(
                    item['omittedRetiredPreparationBytes'] or 0
                    for item in summary['timing'].get('retention', []) if item['projectId']==args.project)
            timing_errors=work/'tail.errors'
            if timing_errors.exists():
                raw=timing_errors.read_text(errors='replace').lower()
                summary['timing']['authorizationError']='permission' in raw or 'authentication' in raw
            workers = {}
            if worker_attempted:
                workers['worker'] = worker_path
            if relay_attempted:
                workers['relay'] = relay_path
            cleanup_resources(summary, workers, database_id)
            wall=summary.pop('clientWallMs',{})
            summary['clientWallMs']={label:{'samples':len(values),'max':max(values),
                'median':sorted(values)[len(values)//2]} for label,values in wall.items()}
            if (args.cron or args.fairness or args.dense or args.capacity_cron) and worker_attempted:
                try:
                    summary['cronScheduleRemoved'] = request(PREFIX + worker_path + '/schedules')[0] == 404
                except Exception:
                    summary['cronScheduleRemoved'] = False
            (out/'measurements.json').write_text(json.dumps(summary,indent=2)+'\n')
            print('Hosted migration evidence:',out.name,flush=True)
            print(json.dumps({key:summary[key] for key in ('workerRemoved','relayRemoved','databaseRemoved',
                'nativeMessagesBeforeMigration','migrationSteps','exactRollbackSettlement','pressure','scheduledPilot',
                'cloudflareCronPilot','settledChatCompaction','mwg5SourceRetirement','combinedProfile','combinedPressure',
                'fairnessCycles','fairnessBackground','denseGraph','capacityTrial','capacityCron','timing')
                if key in summary}),flush=True)
            require(all(value for key, value in summary.items() if key.endswith('Removed')),
                    'Disposable cleanup did not verify')
            if args.capacity_cron and 'capacityCron' in summary:
                require(summary['capacityCron']['loggedOmittedBytes'] > 0,
                        'Scheduled compaction did not report omitted preparation bytes')
            if args.compact_settled_chat and 'coldReopenRevision' in summary.get('settledChatCompaction', {}):
                require(summary['settledChatCompaction']['loggedOmittedBytes'] > 0,
                        'Scheduled compaction produced no positive omitted-preparation measurement')



if __name__=='__main__':
    def interrupted(*args): raise SystemExit(1)
    signal.signal(signal.SIGTERM,interrupted)
    parser = argparse.ArgumentParser(description='Qualify migration and current-state reader replacement in disposable Workers.')
    parser.add_argument('archive', type=Path, help='CI production-bundles.tar')
    parser.add_argument('compatible', type=Path, help='e097d3f compatible Worker build directory')
    parser.add_argument('incompatible', type=Path, help='e6bd178 older Worker build directory')
    parser.add_argument('peer', type=Path, help='hosted_qualification_peer native example binary')
    parser.add_argument('evidence', type=Path, help='private local evidence directory')
    parser.add_argument('--ci-source', help='verified intended release CI merge revision')
    parser.add_argument('--ci-archive-sha256', help='SHA-256 published with that CI release bundle')
    parser.add_argument('--local-source', help='source revision used by the local intended release build')
    parser.add_argument('--local-archive-sha256', help='verified SHA-256 of the locally built release archive')
    parser.add_argument('--retire-mwg5-source', action='store_true',
                        help='qualify archive retirement on the disposable project under actual Cron')
    parser.add_argument('--compact-settled-chat', action='store_true',
                        help='qualify settled journal pressure retirement on the disposable project under actual Cron')
    parser.add_argument('--inspection-worker', type=Path, help='selected Workerd bundle for read-only observation after recovery')
    parser.add_argument('--dense-split-cold', action='store_true',
                        help='reproduce cold recovery before the remaining competing commits enter custody')
    parser.add_argument('--messages', type=int, default=65, choices=(12, 65))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--pressure', action='store_true', help='qualify the isolated admission budget instead of code replacement')
    parser.add_argument('--capacity-profile', choices=('near','low'),
                        help='exercise 96 MB under bounded high allocation or maximum simultaneous publication debt')
    parser.add_argument('--capacity-bytes', type=int, default=96_000_000, choices=(96_000_000, 1_000_000_000),
                        help='admission ceiling for the isolated pressure workload')
    parser.add_argument('--capacity-rollback-source',
                        help='verified source revision of the compatible 1 GB rollback artifact')
    parser.add_argument('--capacity-rollback-sha256',
                        help='verified WASM digest of the compatible 1 GB rollback artifact')
    parser.add_argument('--capacity-cron', action='store_true',
                        help='exercise real scheduled delivery, recovery and retention at high allocation')
    parser.add_argument('--capacity-seed-worker', type=Path,
                        help='selected qualification bundle used only to populate synthetic authenticated history')
    mode.add_argument('--scheduled', action='store_true', help='manually invoke the hosted production scheduler instead of code replacement')
    mode.add_argument('--cron', action='store_true', help='wait for a real Cloudflare Cron event instead of manually invoking the handler')
    mode.add_argument('--fairness', action='store_true', help='observe two independent projects across real Cron cycles')
    mode.add_argument('--dense', action='store_true', help='observe actual native hosted yield and cold replay recovery')
    mode.add_argument('--near-profile', action='store_true', help='measure migration overlap on near-ceiling signed MWG5 history')
    mode.add_argument('--combined-pressure', action='store_true', help='qualify near-limit migration with stored output and pressure')
    mode.add_argument('--combined', action='store_true', help='include a second conversation with a genuine deferred input and recover after promotion')
    main(parser.parse_args())
