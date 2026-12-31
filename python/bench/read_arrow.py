"""Reads a file's first table into a pyarrow Table (reader.to_arrow) and prints the time and the most memory the
process held (Linux and macOS). The same workload as cpp/bench/read_arrow.cpp: the core's Arrow IPC stream decoded
whole into an in-memory table, so the figures compare.

    python bench/read_arrow.py big.jzm

Needs pyarrow (pip install jazmin[arrow]). The file: node rust/bench/make-file.mjs big.jzm 200000 (from the repository
root). A key is taken from JAZMIN_KEY. Run it several times: one run says little.
"""

import os
import sys
import time

import jazmin


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    path = sys.argv[1]
    started = time.perf_counter()
    with jazmin.open(path, key=os.environ.get("JAZMIN_KEY")) as reader:
        table = reader.to_arrow()
        rows, cols = table.num_rows, table.num_columns
    took = round((time.perf_counter() - started) * 1000)
    try:
        import resource

        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        peak = f"{peak if sys.platform != 'darwin' else peak // 1024} kB"
    except ImportError:  # Windows
        peak = "not measured"
    print(f"{rows} rows x {cols} cols into a pyarrow table in {took} ms; peak memory: {peak}")


if __name__ == "__main__":
    main()
