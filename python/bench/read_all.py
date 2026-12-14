"""Reads every row of a file and prints the time and the most memory the process held (Linux and macOS).

    python bench/read_all.py big.jzm                      # rows as dicts, one at a time
    python bench/read_all.py big.jzm '{"country":"ZA"}'   # the rows a filter selects
    python bench/read_all.py big.jzm --columns            # to_columns(): a list for each column
    python bench/read_all.py big.jzm --pandas             # to_pandas()

The file: node rust/bench/make-file.mjs big.jzm (from the repository root). A key is taken from JAZMIN_KEY.
Run it several times: one run says little.
"""

import json
import os
import sys
import time

import jazmin


def main():
    arguments = sys.argv[1:]
    if not arguments:
        sys.exit(__doc__)
    path, mode = arguments[0], arguments[1] if len(arguments) > 1 else None
    started = time.perf_counter()
    with jazmin.open(path, key=os.environ.get("JAZMIN_KEY")) as reader:
        if mode == "--columns":
            lists = reader.to_columns()
            rows, values = len(next(iter(lists.values()))), sum(len(v) for v in lists.values())
        elif mode == "--pandas":
            frame = reader.to_pandas()
            rows, values = len(frame), frame.size
        else:
            rows = values = 0
            for row in reader.find(json.loads(mode) if mode else None):
                rows += 1
                values += len(row)
    took = round((time.perf_counter() - started) * 1000)
    try:
        import resource

        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        peak = f"{peak if sys.platform != 'darwin' else peak // 1024} kB"
    except ImportError:  # Windows
        peak = "not measured"
    print(f"{rows} rows, {values} values read in {took} ms; peak memory: {peak}")


if __name__ == "__main__":
    main()
