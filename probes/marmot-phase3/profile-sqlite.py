#!/usr/bin/env python3
"""Report page usage and record-family sizes from an isolated Workerd fixture."""

import argparse
import json
from pathlib import Path
import sqlite3
import tempfile


TABLE = "marmot_granular"
ARCHIVE = "retained_mwg5_source_rehearsal"


def open_fixture(root):
    databases = []
    for path in root.glob("v3/do/**/*.sqlite"):
        connection = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
        has_table = connection.execute(
            "SELECT 1 FROM sqlite_schema WHERE name = ? AND type = 'table'", (TABLE,)
        ).fetchone()
        if has_table:
            databases.append(connection)
        else:
            connection.close()
    if len(databases) != 1:
        raise ValueError(f"expected one synthetic granular database, found {len(databases)}")
    return databases[0]


def allocation(db):
    page_size = db.execute("PRAGMA page_size").fetchone()[0]
    page_count = db.execute("PRAGMA page_count").fetchone()[0]
    free_pages = db.execute("PRAGMA freelist_count").fetchone()[0]
    objects = {}
    for name, kind, pages, total, payload, unused in db.execute(
        """SELECT name, pagetype, count(*), sum(pgsize), sum(payload), sum(unused)
           FROM dbstat GROUP BY name, pagetype ORDER BY name, pagetype"""
    ):
        objects.setdefault(name, {})[kind] = {
            "pages": pages, "allocatedBytes": total, "payloadBytes": payload, "unusedBytes": unused,
        }
    return {"pageSize": page_size, "allocatedBytes": page_size * page_count,
            "freeBytes": page_size * free_pages, "objects": objects}


def families(db):
    return {
        family: {"rows": count, "sealedBytes": sealed, "logicalKeyBytes": keys}
        for family, count, sealed, keys in db.execute(
            """SELECT family, count(*), sum(length(sealed)), sum(length(name))
               FROM marmot_granular GROUP BY family ORDER BY family"""
        )
    }


def compact_models(source, folder):
    # This database is never opened by Watchdog. The archive-free model
    # deliberately omits a referenced record to isolate its physical cost.
    with sqlite3.connect(folder / "allocation-model.sqlite") as copy:
        source.backup(copy)
        copy.execute("VACUUM")
        with_archive = allocation(copy)
        copy.execute("DELETE FROM marmot_granular WHERE family = ?", (ARCHIVE,))
        copy.commit()
        copy.execute("VACUUM")
        return {"compactWithArchive": with_archive, "compactWithoutArchive": allocation(copy)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture_root", type=Path)
    parser.add_argument("label")
    parser.add_argument("--compact-models", action="store_true")
    args = parser.parse_args()
    source = open_fixture(args.fixture_root)
    try:
        result = {"label": args.label, "live": allocation(source), "families": families(source)}
        if args.compact_models:
            with tempfile.TemporaryDirectory(prefix="watchdog-sqlite-model-") as temp:
                result.update(compact_models(source, Path(temp)))
        print(json.dumps(result, sort_keys=True, separators=(",", ":")))
    finally:
        source.close()


if __name__ == "__main__":
    main()
