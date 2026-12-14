#!/usr/bin/env python3
"""Measure the B10 release CLI and its instrumented virtual timetable."""

import argparse
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import tempfile
from time import perf_counter_ns


TRAIN_COUNTS = (16, 32, 64)
QUALIFICATION_TRAIN_COUNTS = (2, 4, 8, *TRAIN_COUNTS)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def percentiles(samples):
    ordered = sorted(samples)
    return {"p50": median(ordered), "p95": ordered[math.ceil(0.95 * len(ordered)) - 1]}


def timed_cli(binary, arguments, output, errors):
    # File descriptors keep child I/O out of Python's timing and avoid pipe backpressure.
    with open(os.devnull, "rb") as stdin, output.open("wb") as stdout, errors.open("wb") as stderr:
        file_actions = [
            (os.POSIX_SPAWN_DUP2, stdin.fileno(), 0),
            (os.POSIX_SPAWN_DUP2, stdout.fileno(), 1),
            (os.POSIX_SPAWN_DUP2, stderr.fileno(), 2),
        ]
        start = perf_counter_ns()
        pid = os.posix_spawn(binary, [str(binary), *map(str, arguments)], os.environ,
                             file_actions=file_actions)
        _, status, usage = os.wait4(pid, 0)
        wall_ns = perf_counter_ns() - start

    if os.waitstatus_to_exitcode(status) != 0:
        raise RuntimeError(f"{arguments[0]} failed: {errors.read_text(errors='replace').strip()}")

    return {
        "wall_ns": wall_ns,
        "cpu_seconds": usage.ru_utime + usage.ru_stime,
    }


def peak_rss_kib(gnu_time, binary, arguments, output, rss_file):
    # A fresh GNU time process forks the target with a small RSS. A direct
    # wait4 from Python can include Python's larger pre-exec high-water mark.
    with output.open("wb") as stdout:
        subprocess.run([gnu_time, "-f", "%M", "-o", rss_file, binary, *arguments],
                       stdout=stdout, check=True)
    return int(rss_file.read_text().strip())


def cli_summary(samples, rss_samples_kib, ticks):
    return {
        "wall_ms": percentiles([value["wall_ns"] / 1e6 for value in samples]),
        "cpu_ms": percentiles([value["cpu_seconds"] * 1000 for value in samples]),
        "cpu_percent": median(
            [100 * value["cpu_seconds"] / (value["wall_ns"] / 1e9) for value in samples]
        ),
        "peak_rss_mib": max(rss_samples_kib) / 1024,
        "ticks_per_second": median([ticks * 1e9 / value["wall_ns"] for value in samples]),
    }


def workload_summary(report, train_count):
    scenario = report["scenario"]
    track = scenario["track"]
    trains = scenario["locomotives"]
    scheduled = scenario["timetable"]["movements"]
    completed = report["steps"][-1]["state"]["movements"]
    if len(trains) != train_count or set(completed) != {row["id"] for row in scheduled}:
        raise RuntimeError(f"{train_count} trains: report does not cover the configured timetable")
    if any(row["status"] != "completed" for row in completed.values()):
        raise RuntimeError(f"{train_count} trains: timetable did not complete")

    results = Counter(row["result"] for step in report["steps"] for row in step["dispatches"])
    train_lengths = [train["length_mm"] for train in trains]
    cruise_speeds = [train["cruise_speed_mm_per_tick"] for train in trains]
    delay_ticks = [completed[row["id"]]["departed_tick"] - row["departure_tick"] for row in scheduled]
    return {
        "trains": train_count,
        "blocks": len(track["blocks"]),
        "points": len(track["points"]),
        "routes": len(track["routes"]),
        "ticks": len(report["steps"]),
        "route_lengths_in_blocks": Counter(len(route["blocks"]) for route in track["routes"]),
        "train_length_mm": [min(train_lengths), max(train_lengths)],
        "cruise_speed_mm_per_tick": [min(cruise_speeds), max(cruise_speeds)],
        "completed_movements": len(completed),
        "last_arrival_tick": max(row["arrived_tick"] for row in completed.values()),
        "dispatch_results": results,
        "dispatch_attempts_per_tick": sum(results.values()) / len(report["steps"]),
        "scheduled_to_granted_ticks": {**percentiles(delay_ticks), "max": max(delay_ticks)},
        "workload_seed": None,
    }


def benchmark_case(binary, gnu_time, train_count, warmups, runs, directory):
    scenario_file = directory / "scenario.json"
    reference_file = directory / "reference-report.json"
    output_file = directory / "output.json"
    error_file = directory / "stderr.txt"
    rss_file = directory / "peak-rss.txt"
    scenario = subprocess.check_output([binary, "benchmark-scenario", str(train_count)])
    scenario_file.write_bytes(scenario)
    reference = subprocess.check_output([binary, "simulate", scenario_file])
    reference_file.write_bytes(reference)
    report = json.loads(reference)
    workload = workload_summary(report, train_count)
    ack_count = sum(len(step["acknowledgements"]) for step in report["steps"])

    simulation_samples = []
    replay_samples = []
    tick_samples = []
    ack_samples = []
    for iteration in range(warmups + runs):
        simulation = timed_cli(binary, ["simulate", scenario_file], output_file, error_file)
        if output_file.read_bytes() != reference:
            raise RuntimeError(f"{train_count} trains: simulation output changed on run {iteration + 1}")
        replay = timed_cli(binary, ["replay", reference_file], output_file, error_file)
        if output_file.read_bytes() != reference:
            raise RuntimeError(f"{train_count} trains: replay output changed on run {iteration + 1}")

        profile = json.loads(subprocess.check_output([binary, "benchmark-timetable", scenario_file]))
        if profile["report"] != report:
            raise RuntimeError(f"{train_count} trains: instrumentation changed the report")
        if len(profile["tick_elapsed_ns"]) != workload["ticks"] or len(profile["command_ack_elapsed_ns"]) != ack_count:
            raise RuntimeError(f"{train_count} trains: instrumentation returned incomplete timings")
        if iteration >= warmups:
            simulation_samples.append(simulation)
            replay_samples.append(replay)
            tick_samples.extend(profile["tick_elapsed_ns"])
            ack_samples.extend(profile["command_ack_elapsed_ns"])

    rss_samples = {"simulate": [], "replay": []}
    for _ in range(runs):
        for operation, source in (("simulate", scenario_file), ("replay", reference_file)):
            sample = peak_rss_kib(gnu_time, binary, (operation, source), output_file, rss_file)
            if output_file.read_bytes() != reference:
                raise RuntimeError(f"{train_count} trains: RSS measurement changed {operation} output")
            rss_samples[operation].append(sample)

    return {
        **workload,
        "scenario_sha256": sha256(scenario),
        "report_sha256": sha256(reference),
        "report_bytes": len(reference),
        "simulate": cli_summary(simulation_samples, rss_samples["simulate"], workload["ticks"]),
        "replay": cli_summary(replay_samples, rss_samples["replay"], workload["ticks"]),
        "tick_us": percentiles([value / 1000 for value in tick_samples]),
        "command_ack_us": percentiles([value / 1000 for value in ack_samples]),
        "samples": {
            "simulate": simulation_samples,
            "replay": replay_samples,
            "simulate_peak_rss_kib": rss_samples["simulate"],
            "replay_peak_rss_kib": rss_samples["replay"],
            "tick_elapsed_ns": tick_samples,
            "command_ack_elapsed_ns": ack_samples,
        },
    }


def environment(binary):
    repo = Path(__file__).resolve().parents[1]
    git_revision = None
    git_dirty = None
    if (repo / ".git").exists():
        git_revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
        git_dirty = bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=repo))

    cpu_model = platform.processor() or None
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text().splitlines():
            if line.startswith("model name"):
                cpu_model = line.split(":", 1)[1].strip()
                break

    return {
        "platform": platform.platform(),
        "processor": cpu_model,
        "logical_cpus": os.cpu_count(),
        "available_logical_cpus": len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else None,
        "python_version": platform.python_version(),
        "pinned_rust_toolchain": (repo / "rust-toolchain.toml").read_text() if (repo / "rust-toolchain.toml").exists() else None,
        "checkout_revision": git_revision,
        "checkout_dirty": git_dirty,
        "binary_sha256": sha256(binary.read_bytes()),
    }


def print_summary(results):
    print("| Trains | Movements | Last arrival tick | Simulate p50 / p95 ms | Replay p50 / p95 ms | Tick p50 / p95 µs | Virtual command p50 / p95 µs | Peak RSS MiB (sim / replay) |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for case in results:
        simulate, replay = case["simulate"], case["replay"]
        columns = [str(case[field]) for field in ("trains", "completed_movements", "last_arrival_tick")]
        for pair in (simulate["wall_ms"], replay["wall_ms"], case["tick_us"], case["command_ack_us"]):
            columns.append(f"{pair['p50']:.3f} / {pair['p95']:.3f}")
        columns.append(f"{simulate['peak_rss_mib']:.1f} / {replay['peak_rss_mib']:.1f}")
        print("| " + " | ".join(columns) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Path to the Rust release executable")
    parser.add_argument("--warmups", type=int, default=5)
    parser.add_argument("--runs", type=int, default=25)
    parser.add_argument("--trains", type=int, nargs="+", choices=QUALIFICATION_TRAIN_COUNTS,
                        default=TRAIN_COUNTS, help="Fleet sizes to measure (default: 16, 32, 64)")
    parser.add_argument("--output", type=Path, help="Write metrics and raw samples as JSON")
    args = parser.parse_args()
    if args.warmups < 0 or args.runs < 1:
        parser.error("--warmups must be non-negative and --runs must be positive")
    if platform.system() != "Linux":
        parser.error("Linux is required for per-process CPU and peak RSS sampling")
    gnu_time = shutil.which("time")
    if gnu_time is None:
        parser.error("GNU time is required for per-process peak RSS sampling")
    version = subprocess.run([gnu_time, "--version"], capture_output=True, check=False, text=True)
    if version.returncode != 0 or "GNU" not in version.stdout:
        parser.error("GNU time is required for per-process peak RSS sampling")
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error("binary must be an executable file")

    machine = environment(binary)
    with tempfile.TemporaryDirectory(prefix="mrc-b10-") as path:
        cases = [benchmark_case(binary, gnu_time, count, args.warmups, args.runs, Path(path))
                 for count in args.trains]
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        benchmark = {
            "environment": machine,
            "warmups": args.warmups,
            "runs": args.runs,
            "rss_runs_per_operation": args.runs,
            "cases": cases,
        }
        args.output.write_text(json.dumps(benchmark, indent=2) + "\n", encoding="utf-8")
    print_summary(cases)


if __name__ == "__main__":
    main()
