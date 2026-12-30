import argparse
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

from hosted_qualification import (
    ACCOUNT_ID, ARCHIVE_HASH, PREFIX, WASM_HASH, WRANGLER, WRAPPER, api, call,
    cleanup_resources, credentials, deploy_command, digest, make_keys,
    request, require, tool_versions, tracked, unpack, wrangler_env,
)

PROJECT = 'phase3b-hosted-smoke'
READER_HASHES = {
    'incompatible': 'c5a7882451db43f0b3b5b24c550097af2a698eb00e50461a417ee57caa68454c',
    'compatible': 'bcb358bc1e093812b1136f50b796caa354e29715c973eb40d9d7b82122606d5a',
}
READER_GLUE_HASHES = {
    'incompatible': 'b6b6b0bdf626c0786b7656e059121d33aa738f9f0f8f1c005584ca920288dc7b',
    'compatible': '337f40431c065503656e34a283b5d835a4292b31246f2eab56bc9d2ab881fe1d',
}
READER_SHIM_HASH = 'ac99177861405a6046923cbacabbd6adfa1853a56d0c679b9f5e09097c2f4728'
OPERATIONS = ['onboard','create_group','ingest','send','deliver','reconcile','publication','status','readiness','recover_replay','key_package','join_welcome']


def entry(role, project):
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
    wrapper = wrapper.replace('16384','128000')
    wrapper = wrapper.replace("body.publish || (body.relays ?? []).length", "(body.relays ?? []).some(relay => relay !== env.QUALIFICATION_RELAY)")
    if role == 'scheduled':
        wrapper = wrapper.replace('export default {', 'export default { scheduled: production.scheduled,')
        wrapper = wrapper.replace("    if (path === '/qualification-activation')", '''
    if (path === '/v1/diagnostics/marmot/onboard') return production.fetch(request, env, ctx);
    if (path === '/qualification-tick') {
      if (env.QUALIFICATION_CRON === 'true') return new Response('cron configured', {status:403});
      await production.scheduled({cron:'* * * * *', scheduledTime:Date.now(), noRetry(){}}, env, ctx);
      return Response.json({tickComplete:true});
    }
    if (path === '/qualification-d1') {
      const row = await env.DB.prepare("SELECT COUNT(*) AS leases FROM scheduler_leases WHERE job_name='marmot-sync:orders'").first();
      const scheduled = await env.DB.prepare("SELECT state, COUNT(*) AS count FROM alert_outbox WHERE project_id='orders' AND destination='marmot' GROUP BY state").all();
      return Response.json({leases:row.leases, states:scheduled.results});
    }
    if (path === '/qualification-activation')''')
    elif role != 'writer':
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
    cpu=[]; wall=[]; events=0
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
    return {'eventCount':events,'cpuSampleCount':len(cpu),'cpuMaxMs':max(cpu,default=None),
        'wallSampleCount':len(wall),'wallMaxMs':max(wall,default=None)}


def relay_events(relay, filter):
    require(re.fullmatch(r'wss://marmot-qualification-[a-f0-9]{10}\.[a-z0-9-]+\.workers\.dev/[a-f0-9]{48}', relay),
        'unexpected synthetic relay URL')
    script = r"""
const socket = new WebSocket(process.env.FIXTURE_RELAY);
const filter = JSON.parse(require('node:fs').readFileSync(0,'utf8'));
const timer = setTimeout(() => process.exit(2), 5000);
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
    result=subprocess.run(['node','-e',script],input=json.dumps(filter),capture_output=True,text=True,
        env=dict(os.environ,FIXTURE_RELAY=relay),timeout=10)
    require(result.returncode==0,'Could not query the isolated relay')
    return json.loads(result.stdout)


def relay_event(relay, event_id):
    found=relay_events(relay,{'ids':[event_id]})
    require(len(found)==1 and found[0]['id']==event_id,'The isolated relay lost the exact signed event')
    return found[0]


def exercise(args, deploy, origin, relay, operator, grant, summary):
    sender=make_keys()
    with subprocess.Popen([str(args.peer.resolve())],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,bufsize=1) as native:
        def peer(action,**fields):
            native.stdin.write(json.dumps({'op':action,**fields})+'\n')
            native.stdin.flush()
            result=json.loads(native.stdout.readline())
            require('error' not in result, f'Native peer {action} failed')
            return result
        def op(action,expected=200,**fields):
            body={'op':action,**fields}
            for attempt in range(5):
                code,data,elapsed=call(origin,'/qualification',operator,body)
                if data or code not in (404,500,502,503,504) or action=='recover_replay':
                    break
                print(f'Retrying exact {action} after unstructured HTTP {code}', flush=True)
                time.sleep(2)
            failure=data.get('failure') or {}
            reason=failure.get('code') or failure.get('reason') or data.get('error') or data.get('messagePhase')
            require(code==expected,f'Hosted {action}: HTTP {code}, status {reason}')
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
        if args.near_profile or args.combined:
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
        if args.combined:
            package = op('key_package')
            secondary = peer('create_secondary', event=package['event'], recipient=sender['pubkey'], relay=relay)
            require(op('join_welcome', welcome=secondary['welcome']).get('joined'),
                    'Hosted second conversation did not install its native Welcome')
            secondary_group = secondary['group']
            require(group != secondary_group and op('status').get('groups') == 2,
                    'Combined profile requires two installed conversations')
            future = peer('secondary_update', group=secondary_group, text='deferred through hosted migration')
            require(op('ingest', message=future['message']).get('chats') == [],
                    'Future-epoch input became visible before the enabling commit')
        params={'groupIdHex':group,'operationId':'hosted-pending','text':'exact hosted pending chat'}
        prepared=op('send',**params)
        event_id=prepared['messageEventId']
        stable=revision()
        info=activate('MWG5','MWIL',1,stable,'preflight')
        require(info['liveMessageCount']>=count,'Hosted migration preflight lost native messages')
        summary['migrationPreflight']={k:info.get(k) for k in ('sourceSealedBytes','liveMessageCount','liveMessageSealedBytes','sqliteDatabaseBytes','settlementReserveBytes','pendingOutputSealedBytes','imageSealedBytes','typedOpenMlsSealedBytes')}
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
        while steps<128:
            progress=activate('MWG5','MWIL',1,stable,'stage')
            steps+=1
            maximum_write=max(maximum_write,progress.get('trace',{}).get('payloadWritten',0))
            check=op('readiness')['storageCapacity']
            require(check['committedRevision']==stable,'Migration exposed staged authority')
            peak=max(peak,check.get('sqliteDatabaseBytes',0))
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
        if args.scheduled or args.cron:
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
                    rendered = sum(len(peer('ingest', message=e)['chats']) for e in new_chats)
                    require(rendered == 1, 'Native peer did not decrypt exactly one scheduled alert')
                    require(all(peer('inspect_trigger', message=e)['kind'] == 446 for e in new_wraps),
                            'Synthetic push server did not unwrap the scheduled push')
                    measured['nativeRenderedAlerts'] = rendered
                    break
                time.sleep(15 if args.cron else 31)
            require(measured.get('nativeRenderedAlerts') == 1, 'Hosted scheduled alert did not complete')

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
        if args.pressure:
            requests=[]
            denied=None
            for i in range(10):
                params={'groupIdHex':group,'operationId':f'pressure-{i}','text':f'hosted pressure alert {i}'}
                before=revision()
                code,data,_=call(origin,'/qualification',operator,{'op':'send',**params})
                if code == 400:
                    require((data.get('failure') or {}).get('code')=='storage_capacity_exhausted',
                        'Elective admission failed for a reason other than the settlement budget')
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
            restart()
            pressure['coldRestart'] = True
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
        native.stdin.close()


def main(args):
    os.umask(0o077)
    require(re.fullmatch(r'[a-f0-9]{32}', ACCOUNT_ID), 'Select the authorized qualification account explicitly.')
    credentials()
    require(digest(args.archive) == ARCHIVE_HASH, 'CI release archive hash mismatch')
    require(args.peer.is_file(),'Run the official SQLite peer build first')
    versions = tool_versions()
    args.project = 'orders' if args.scheduled or args.cron else PROJECT
    args.rollback = not (args.pressure or args.scheduled or args.cron or args.near_profile or args.combined)
    readers = {'compatible': args.compatible, 'incompatible': args.incompatible}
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
    summary={'worker':name,'relayWorker':relay_name,'writerWasmSha256':WASM_HASH,'readers':READER_HASHES,
        'nativePeerSha256':digest(args.peer), 'toolVersions':versions}
    if not args.rollback:
        summary.pop('readers')
    worker_attempted=relay_attempted=False
    database_id=None
    with tempfile.TemporaryDirectory(prefix='watchdog-hosted-migration-') as scratch:
        work=Path(scratch)
        tails=[]
        try:
            unpack(args.archive, work)
            for role, reader in (readers.items() if args.rollback else []):
                (work/role).mkdir()
                for file in ('index.js','index_bg.wasm','worker/shim.mjs'):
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
            def deploy(role, synthetic_catalog=None):
                nonlocal worker_attempted
                if synthetic_catalog:
                    sender, package = synthetic_catalog
                    catalog = json.loads(tracked('examples/orders/catalog.json'))
                    catalog['monitors'][0]['http']['path'] = '/qualification-synthetic-monitor'
                    config = worker_config(name, database_id, relay)
                    config = config.replace('WATCHDOG_ENABLED = "false"', 'WATCHDOG_ENABLED = "true"')
                    config = config.replace('ALERTS_ENABLED = "false"', 'ALERTS_ENABLED = "true"')
                    monitor = 'https://' + urlsplit(relay).netloc
                    flags = dict(ENABLE_MARMOT='true', ENABLE_ORDERS_API='true',
                                 WATCHDOG_CATALOG=json.dumps(catalog), MARMOT_BOOTSTRAP_RELAYS=relay,
                                 ORDERS_READY_URL=monitor, FAILURE_THRESHOLD='1')
                    if args.cron:
                        flags['QUALIFICATION_CRON'] = 'true'
                        config += '\n[triggers]\ncrons = ["* * * * *"]\n'
                    else:
                        flags['MARMOT_SYNC_SECONDS'] = '30'
                    config = config.replace('[vars]\n', '[vars]\n' + ''.join(
                        f'{key} = {json.dumps(value)}\n' for key, value in flags.items()), 1)
                    (work / 'wrangler.toml').write_text(config)
                    settings = json.loads((work / 'secrets.json').read_text())
                    settings['ORDERS_BOT_NSEC'] = sender['secret']
                    settings['PROJECT_RECIPIENTS'] = json.dumps({'orders':package['pubkey']})
                    (work / 'secrets.json').write_text(json.dumps(settings))
                (work/'qualification.mjs').write_text(entry(role, args.project))
                worker_attempted=True
                deploy_command(work,out/(role+'-deploy.log'),'deploy','--config','wrangler.toml','--secrets-file','secrets.json',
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
            exercise(args, deploy, origin, relay, operator, grant, summary)
        finally:
            for process in tails:
                if process.poll() is None:
                    os.killpg(process.pid,signal.SIGINT)
                    try: process.wait(timeout=6)
                    except subprocess.TimeoutExpired:
                        os.killpg(process.pid,signal.SIGTERM)
                        process.wait(timeout=6)
            summary['timing']=tail_summary(work/'tail.json')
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
            if args.cron and worker_attempted:
                try:
                    summary['cronScheduleRemoved'] = request(PREFIX + worker_path + '/schedules')[0] == 404
                except Exception:
                    summary['cronScheduleRemoved'] = False
            (out/'measurements.json').write_text(json.dumps(summary,indent=2)+'\n')
            print('Hosted migration evidence:',out.name,flush=True)
            print(json.dumps({key:summary[key] for key in ('workerRemoved','relayRemoved','databaseRemoved',
                'nativeMessagesBeforeMigration','migrationSteps','exactRollbackSettlement','pressure','scheduledPilot','cloudflareCronPilot','combinedProfile','timing') if key in summary}),flush=True)
            require(all(value for key, value in summary.items() if key.endswith('Removed')),
                    'Disposable cleanup did not verify')



if __name__=='__main__':
    def interrupted(*args): raise SystemExit(1)
    signal.signal(signal.SIGTERM,interrupted)
    parser = argparse.ArgumentParser(description='Qualify migration and current-state reader replacement in disposable Workers.')
    parser.add_argument('archive', type=Path, help='CI production-bundles.tar')
    parser.add_argument('compatible', type=Path, help='e097d3f compatible Worker build directory')
    parser.add_argument('incompatible', type=Path, help='e6bd178 older Worker build directory')
    parser.add_argument('peer', type=Path, help='hosted_qualification_peer native example binary')
    parser.add_argument('evidence', type=Path, help='private local evidence directory')
    parser.add_argument('--messages', type=int, default=65, choices=(12, 65))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--pressure', action='store_true', help='qualify the isolated admission budget instead of code replacement')
    mode.add_argument('--scheduled', action='store_true', help='manually invoke the hosted production scheduler instead of code replacement')
    mode.add_argument('--cron', action='store_true', help='wait for a real Cloudflare Cron event instead of manually invoking the handler')
    mode.add_argument('--near-profile', action='store_true', help='measure migration overlap on near-ceiling signed MWG5 history')
    mode.add_argument('--combined', action='store_true', help='include a second conversation with a genuine deferred input and recover after promotion')
    main(parser.parse_args())
