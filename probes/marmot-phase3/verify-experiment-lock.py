"""Reject any package change beyond moving the exact MDK tree to scratch paths."""

import re
import sys
from pathlib import Path


mdk_source = 'git+https://github.com/marmot-protocol/mdk?rev=ca52a04718628f08ed76b777df9c444594074182#ca52a04718628f08ed76b777df9c444594074182'


def packages(path, allowed_test_packages=()):
    found = []
    for block in Path(path).read_text().split('[[package]]')[1:]:
        fields = dict(re.findall(r'^(name|version|source|checksum) = "([^"]*)"$', block, re.M))
        if fields.get('source') == mdk_source:
            fields.pop('source')
        if fields.get("name") not in allowed_test_packages:
            found.append(tuple(sorted(fields.items())))
    return sorted(found)


test_only = {'tempfile', 'fastrand'} if sys.argv[3:] == ['--upstream-tests'] else set()
if packages(sys.argv[1], test_only) != packages(sys.argv[2], test_only):
    raise SystemExit('the isolated experiment changed other package identities')
