"""Reject any package change beyond moving the exact MDK tree to scratch paths."""

import re
import sys
from pathlib import Path


mdk_source = 'git+https://github.com/marmot-protocol/mdk?rev=ca52a04718628f08ed76b777df9c444594074182#ca52a04718628f08ed76b777df9c444594074182'


def packages(path):
    found = []
    for block in Path(path).read_text().split('[[package]]')[1:]:
        fields = dict(re.findall(r'^(name|version|source|checksum) = "([^"]*)"$', block, re.M))
        if fields.get('source') == mdk_source:
            fields.pop('source')
        found.append(tuple(sorted(fields.items())))
    return sorted(found)


if packages(sys.argv[1]) != packages(sys.argv[2]):
    raise SystemExit('the isolated experiment changed other package identities')
