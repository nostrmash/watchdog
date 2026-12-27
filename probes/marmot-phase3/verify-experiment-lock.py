"""Reject any package change beyond moving the exact MDK tree to scratch paths."""

import re
import sys
from pathlib import Path


mdk_source = 'git+https://github.com/marmot-protocol/mdk?rev=ca52a04718628f08ed76b777df9c444594074182#ca52a04718628f08ed76b777df9c444594074182'


openmls_source = "git+https://github.com/openmls/openmls.git?rev=6100df3fb1d8c3eeab53e349fcbd621f98c44fe2#6100df3fb1d8c3eeab53e349fcbd621f98c44fe2"


def packages(path, allowed_test_packages=(), memory_override=False):
    found = []
    for block in Path(path).read_text().split('[[package]]')[1:]:
        fields = dict(re.findall(r'^(name|version|source|checksum) = "([^"]*)"$', block, re.M))
        scratch_openmls = memory_override and fields.get("name") == "openmls_memory_storage" and fields.get("source") == openmls_source
        if fields.get('source') == mdk_source or scratch_openmls:
            fields.pop('source')
        if fields.get("name") not in allowed_test_packages:
            found.append(tuple(sorted(fields.items())))
    return sorted(found)


test_only = {'tempfile', 'fastrand'} if sys.argv[3:] == ['--upstream-tests'] else set()
memory_override = "--openmls-memory" in sys.argv[3:]
if packages(sys.argv[1], test_only, memory_override) != packages(sys.argv[2], test_only, memory_override):
    raise SystemExit('the isolated experiment changed other package identities')
