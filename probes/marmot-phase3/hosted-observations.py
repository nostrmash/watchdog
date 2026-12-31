"""Summarize Workers Logs for one previously provisioned qualification run."""

import argparse
import json
import re
import time
from pathlib import Path

from hosted_qualification import PREFIX, request, require


RECOVERY_FIELDS = (
    'projectId', 'state', 'steps', 'batches', 'settledOutputs', 'settledChats',
    'custodyTransferred', 'nativeYields', 'maxNativeYieldProbes', 'reads',
    'writes', 'readBytes', 'writtenBytes', 'elapsedMs', 'blockedGroups',
)
TIMING_FIELDS = ('cpuTimeMs', 'wallTimeMs')


def recovery_log(value):
    if isinstance(value, dict):
        if value.get('event') == 'marmot_recovery_cycle':
            return {field: value[field] for field in RECOVERY_FIELDS if field in value}
        for item in value.values():
            if recovery := recovery_log(item):
                return recovery
    elif isinstance(value, list):
        for item in value:
            if recovery := recovery_log(item):
                return recovery
    elif isinstance(value, str) and value.startswith('{') and 'marmot_recovery_cycle' in value:
        try:
            return recovery_log(json.loads(value))
        except ValueError:
            return None
    return None


def observe(directory):
    worker = directory.name
    identities = json.loads((directory / 'resource-identities.json').read_text())
    require(re.fullmatch(r'marmot-qualification-[a-f0-9]{10}', worker)
            and identities['worker'] == worker, 'Expected one known disposable Worker')
    start = (directory / 'writer-deploy.log').stat().st_mtime
    evidence = directory / 'measurements.json'
    end = evidence.stat().st_mtime if evidence.exists() else time.time()
    limit = 2000
    status, page = request(PREFIX + '/workers/observability/telemetry/query', 'POST', {
        'queryId': 'watchdog-hosted-qualification', 'dry': True, 'view': 'events', 'limit': limit,
        'timeframe': {'from': int((start - 30) * 1000), 'to': int((end + 30) * 1000)},
        'parameters': {'filters': [{'key': '$metadata.service', 'value': worker,
                                    'operation': 'eq', 'type': 'string'}]},
    })
    require(status == 200 and page.get('success'), f'Workers Logs returned HTTP {status}')
    events = page['result']['events']['events']
    scheduled, recovery = [], []
    samples = {key: [] for key in TIMING_FIELDS}
    for event in events:
        details = event.get('$workers') or {}
        timestamp = event.get('timestamp')
        if cycle := recovery_log(event):
            recovery.append({'timestamp': timestamp, **cycle})
        if details.get('eventType') in ('cron', 'scheduled') and details.get('cpuTimeMs') is not None:
            scheduled.append({'timestamp': timestamp, **{
                key: details[key] for key in ('outcome', *TIMING_FIELDS) if key in details}})
        if details.get('executionModel') == 'durableObject':
            for key, values in samples.items():
                if isinstance(details.get(key), (int, float)):
                    values.append(details[key])
    timing = {}
    for key, values in samples.items():
        if values:
            values.sort()
            timing[key] = {'count': len(values), 'median': values[len(values) // 2],
                           'p95': values[int((len(values) - 1) * .95)], 'max': values[-1]}
    return {'matchingLogs': len(events), 'sampleMayBeTruncated': len(events) >= limit,
            'scheduled': scheduled, 'recoveryCycles': recovery, 'durableObjectTiming': timing}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path, help='Private evidence for one disposable run')
    print(json.dumps(observe(parser.parse_args().directory), indent=2))
