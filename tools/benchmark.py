#!/usr/bin/env python3
"""Measure Foliarch next to other converters.

Every run is a new process, so the times include start-up. The first run of
each case is discarded. Memory is the peak resident size of the process and
its children, whichever is larger.

    cargo build --release
    tools/benchmark.py a.docx b.docx --office2pdf path/to/office2pdf
    tools/benchmark.py --batch directory/with/documents
"""

import argparse
import json
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
# Runs a command and prints its time, CPU time and peak memory.
MEASURE = """
import json, resource, subprocess, sys, time
start = time.perf_counter()
code = subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode
seconds = time.perf_counter() - start
use = resource.getrusage(resource.RUSAGE_CHILDREN)
print(json.dumps([code, seconds, use.ru_utime + use.ru_stime, use.ru_maxrss / 1024]))
"""


def measure(command):
    run = subprocess.run(
        [sys.executable, "-c", MEASURE, *map(str, command)],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(run.stdout)


def converters(args, profile):
    found = {
        "foliarch": lambda source, out: [
            args.foliarch, "convert", source, "-o", out, "--overwrite", "--quiet",
        ],
        "libreoffice": lambda source, out: [
            args.soffice, f"-env:UserInstallation=file://{profile}", "--headless",
            "--convert-to", "pdf", "--outdir", out.parent, source,
        ],
    }
    if args.office2pdf:
        found["office2pdf"] = lambda source, out: [args.office2pdf, source, "-o", out]
    return found


def single(args, work, profile):
    rows = []
    for source in args.files:
        for name, command in converters(args, profile).items():
            target = work / name / f"{source.stem}.pdf"
            target.parent.mkdir(exist_ok=True)
            runs = [measure(command(source, target)) for _ in range(args.runs + 1)][1:]
            if any(run[0] for run in runs) or not target.exists():
                rows.append({"file": source.name, "converter": name, "failed": True})
                continue
            _, seconds, cpu, memory = map(statistics.median, zip(*runs))
            rows.append({
                "file": source.name,
                "converter": name,
                "seconds": round(seconds, 3),
                "cpu_seconds": round(cpu, 3),
                "peak_mb": round(memory),
                "output_kb": round(target.stat().st_size / 1024),
            })
    return rows


def batch(args, work, profile):
    files = sorted(path for path in args.batch.rglob("*") if path.is_file())
    source = work / "batch"
    source.mkdir()
    for i, path in enumerate(files):
        shutil.copy(path, source / f"{i:05}{path.suffix}")
    inputs = sorted(source.iterdir())
    rows = []
    commands = {
        f"foliarch, {jobs} thread(s)": [
            args.foliarch, "convert", source, "--to", "pdf", "--jobs", jobs, "--quiet",
        ]
        for jobs in dict.fromkeys([1, 2, os.cpu_count()])
    }
    commands["libreoffice, 1 process"] = [
        args.soffice, f"-env:UserInstallation=file://{profile}", "--headless",
        "--convert-to", "pdf", *inputs,
    ]
    for name, command in commands.items():
        out = work / "out" / str(len(rows))
        _, seconds, cpu, memory = measure([*command, "--outdir", out])
        done = len(list(out.glob("*.pdf")))
        rows.append({
            "converter": name,
            "files": len(inputs),
            "converted": done,
            "seconds": round(seconds, 2),
            "files_per_second": round(done / seconds, 1),
            "cpu_seconds": round(cpu, 1),
            "peak_mb": round(memory),
        })
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("files", nargs="*", type=pathlib.Path)
    parser.add_argument("--batch", type=pathlib.Path, help="directory for throughput")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--foliarch", default=ROOT / "target/release/foliarch")
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--office2pdf")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        work = pathlib.Path(directory)
        profile = work / "profile"
        rows = single(args, work, profile)
        if args.batch:
            rows += batch(args, work, profile)
    print(json.dumps({"date": time.strftime("%Y-%m-%d"), "results": rows}, indent=1))


if __name__ == "__main__":
    main()
