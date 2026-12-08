#!/usr/bin/env python3
"""Measure static inspect on synthetic halls using Linux wait4 counters."""

import argparse
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile
import time


def seed(hall, size):
    fixture = Path(__file__).resolve().parents[1] / "tests/golden/context_m1/ivar.json"
    hall.mkdir()
    (hall / "ivar.json").write_bytes(fixture.read_bytes())
    (hall / "HALL.md").write_text("# Benchmark hall\n\nKeep a ledger.\n")
    for index in range(size):
        name = f"ledger-{index:04d}"
        skill = hall / ".ivar" / "skills" / name
        skill.mkdir(parents=True)
        (skill / "SKILL.md").write_text(
            f"---\nname: {name}\ndescription: Review ledger {index}\n---\n"
            + "Check each transfer and record the amount in the ledger.\n" * 16
        )


def measure(binary, hall, env):
    start = time.perf_counter()
    run = subprocess.Popen(
        [binary, "context", "inspect"], cwd=hall, env=env, stdout=subprocess.DEVNULL
    )
    _, status, usage = os.wait4(run.pid, 0)
    elapsed_ms = (time.perf_counter() - start) * 1000
    run.returncode = os.waitstatus_to_exitcode(status)
    if run.returncode:
        raise subprocess.CalledProcessError(run.returncode, run.args)
    return elapsed_ms, usage.ru_inblock, usage.ru_oublock, usage.ru_maxrss


def spread(samples):
    return f"{statistics.median(samples):.2f} ({min(samples):.2f}–{max(samples):.2f})"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    args = parser.parse_args()
    if platform.system() != "Linux":
        parser.error("Linux is required for the reported wait4 units.")
    print(platform.platform())
    print("| Skills | Skill bytes | Wall ms | Input block ops | Output block ops | Peak RSS KiB |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: |")
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        home = root / "home"
        home.mkdir()
        env = {"HOME": str(home), "PATH": os.defpath, "IVAR_NO_UPDATE_CHECK": "1"}
        for size in (10, 100, 1000):
            hall = root / f"hall-{size}"
            seed(hall, size)
            measure(args.binary, hall, env)
            runs = [measure(args.binary, hall, env) for _ in range(7)]
            source_bytes = sum(path.stat().st_size for path in hall.rglob("SKILL.md"))
            metrics = " | ".join(map(spread, zip(*runs)))
            print(f"| {size} | {source_bytes} | {metrics} |")


if __name__ == "__main__":
    main()
