"""A file written again in full (spec 11.1)."""

from ._core import update


def compact(file, *, key=None, password=None, progress=None, **options):
    """Writes the file again in full, and gives `row_count` (the rows of its table afterwards; of its first table
    when it has several), `bytes_before` and `bytes_after` (the file's size, read while the file is held), and
    `expired_grants_removed` (how many grants were dropped because their time had passed; 0 in a file that is not
    shared with access keys).

    Appends leave things behind: the rows they deleted or replaced, the file's earlier versions, and a piece of each
    index for each append. Compacting leaves them out and makes each index one piece again. It is `update` with no
    changes: the new version takes the file's place only when it is complete, one writer at a time, and a file
    shared with access keys gets new secrets, with every grant made again (one that has expired is left out).

    `key` or `password` opens the file, as for `update`, and `progress` follows it and can stop it, as there. The
    other keywords are `update`'s for how the file is written: `codec`, `level`, `chunk_rows`, `chunk_bytes`,
    `indexes`, `sorted_by`, `compact_indexes`, and `regroup` (True writes each partition's rows together, as
    `write`'s `regroup`, to merge the many small chunks that appends from many keys leave behind).
    """
    done = update(file, key=key, password=password, progress=progress, _sizes=True, **options)
    return {
        "row_count": done["row_count"],
        "bytes_before": done["bytes_before"],
        "bytes_after": done["bytes_after"],
        "expired_grants_removed": done["expired_grants_removed"],
    }
