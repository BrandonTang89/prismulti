#!/usr/bin/env python3
"""Reusable concurrency and Sylvan GC stress-test runner for prismulti.

Compiles the Rust test binaries once per profile and runs them repeatedly in
parallel across configurable Sylvan worker counts, memory caps, and initial
table ratios to surface race conditions, unprotected DD roots, and GC bugs.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path

DEFAULT_DD_SUITES = (
    "prismulti",
    "dtmc_sym_constr_tests",
    "dtmc_sym_check_tests",
    "mdp_sym_constr_tests",
    "mdp_sym_check_tests",
    "csg_sym_constr_tests",
    "csg_sym_check_tests",
)


@dataclass(frozen=True)
class StressJob:
    profile: str
    suite: str
    binary: Path
    scenario: str
    iteration: int
    workers: int
    memory_cap: int | None
    table_ratio: int | None
    initial_ratio: int | None
    test_threads: int
    timeout_secs: int


@dataclass(frozen=True)
class JobResult:
    job: StressJob
    returncode: int
    duration_secs: float
    timed_out: bool
    output_tail: str

    @property
    def ok(self) -> bool:
        return self.returncode == 0 and not self.timed_out


def parse_int_list(raw: str) -> list[int]:
    return [int(part.strip()) for part in raw.split(",") if part.strip()]


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run prismulti DD test suites concurrently under default and GC-stressed Sylvan configs."
    )
    parser.add_argument(
        "--profiles",
        default="debug,release",
        help="Comma-separated cargo profiles to test: debug, release, or debug,release (default: debug,release).",
    )
    parser.add_argument(
        "--suites",
        default=",".join(DEFAULT_DD_SUITES),
        help=f"Comma-separated test target names to run (default: {','.join(DEFAULT_DD_SUITES)}).",
    )
    parser.add_argument(
        "--workers",
        default="0,1,4",
        help="Comma-separated PRISM_SYLVAN_WORKERS values (default: 0,1,4).",
    )
    parser.add_argument(
        "--repeats",
        type=int,
        default=3,
        help="Iterations per (profile, scenario, workers, suite) combination (default: 3).",
    )
    parser.add_argument(
        "--concurrency",
        type=int,
        default=min(4, os.cpu_count() or 2),
        help="Maximum test-binary processes to execute simultaneously (default: min(4, cpu_count)).",
    )
    parser.add_argument(
        "--test-threads",
        type=int,
        default=16,
        help="Value passed to Rust test harness --test-threads (default: 16).",
    )
    parser.add_argument(
        "--gc-memory-cap",
        type=int,
        default=33_554_432,
        help="PRISM_SYLVAN_MEMORY_CAP in bytes for the GC-stress scenario (default: 33554432 = 32 MiB).",
    )
    parser.add_argument(
        "--gc-initial-ratio",
        type=int,
        default=10,
        help="PRISM_SYLVAN_INITIAL_RATIO for the GC-stress scenario (default: 10).",
    )
    parser.add_argument(
        "--cache-table-ratio",
        type=int,
        default=8,
        help="PRISM_SYLVAN_TABLE_RATIO for the cache-contention scenario (default: 8).",
    )
    parser.add_argument(
        "--mode",
        choices=("all", "both", "default", "gc", "cache"),
        default="all",
        help="Which scenarios to run: all (default+gc+cache), both (default+gc), default, gc, or cache (default: all).",
    )
    parser.add_argument(
        "--timeout",
        type=int,
        default=90,
        help="Per-binary timeout in seconds (default: 90).",
    )
    parser.add_argument(
        "--cargo",
        default="cargo",
        help="Cargo executable to invoke for building tests (default: cargo).",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Skip building and only discover already-compiled test binaries via cargo --no-run.",
    )
    return parser.parse_args()


def discover_test_binaries(
    cargo: str, profile: str, wanted_suites: set[str]
) -> dict[str, Path]:
    cmd = [cargo, "test", "--no-run", "--message-format=json"]
    if profile == "release":
        cmd.append("--release")

    proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        raise RuntimeError(f"Failed to build/discover {profile} tests (rc={proc.returncode})")

    binaries: dict[str, Path] = {}
    for line in proc.stdout.splitlines():
        if not line.startswith("{"):
            continue
        msg = json.loads(line)
        if msg.get("reason") != "compiler-artifact":
            continue
        exe = msg.get("executable")
        if not exe:
            continue
        target = msg.get("target", {})
        name = target.get("name")
        kinds = target.get("kind", [])
        # Prefer the library unittest target for `prismulti` (not the bin target).
        if name == "prismulti" and "lib" not in kinds:
            continue
        if name in wanted_suites:
            binaries[name] = Path(exe)

    missing = wanted_suites - set(binaries)
    if missing:
        raise RuntimeError(
            f"Could not find test binaries for {sorted(missing)} in profile '{profile}'"
        )
    return binaries


def run_job(job: StressJob) -> JobResult:
    env = os.environ.copy()
    env["PRISM_SYLVAN_WORKERS"] = str(job.workers)
    if job.memory_cap is not None:
        env["PRISM_SYLVAN_MEMORY_CAP"] = str(job.memory_cap)
    else:
        env.pop("PRISM_SYLVAN_MEMORY_CAP", None)
    if job.table_ratio is not None:
        env["PRISM_SYLVAN_TABLE_RATIO"] = str(job.table_ratio)
    else:
        env.pop("PRISM_SYLVAN_TABLE_RATIO", None)
    if job.initial_ratio is not None:
        env["PRISM_SYLVAN_INITIAL_RATIO"] = str(job.initial_ratio)
    else:
        env.pop("PRISM_SYLVAN_INITIAL_RATIO", None)

    cmd = [str(job.binary), "--test-threads", str(job.test_threads), "--quiet"]
    start = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            env=env,
            capture_output=True,
            text=True,
            timeout=job.timeout_secs,
            check=False,
        )
        duration = time.monotonic() - start
        combined = (proc.stdout + "\n" + proc.stderr).strip()
        tail = "\n".join(combined.splitlines()[-20:]) if combined else ""
        return JobResult(
            job=job,
            returncode=proc.returncode,
            duration_secs=duration,
            timed_out=False,
            output_tail=tail,
        )
    except subprocess.TimeoutExpired as exc:
        duration = time.monotonic() - start
        out = (exc.stdout or b"") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
        err = (exc.stderr or b"") if isinstance(exc.stderr, bytes) else (exc.stderr or "")
        if isinstance(out, bytes):
            out = out.decode(errors="replace")
        if isinstance(err, bytes):
            err = err.decode(errors="replace")
        combined = (out + "\n" + err).strip()
        tail = "\n".join(combined.splitlines()[-20:]) if combined else ""
        return JobResult(
            job=job,
            returncode=124,
            duration_secs=duration,
            timed_out=True,
            output_tail=tail,
        )


def main() -> int:
    args = parse_args()
    profiles = [p.strip() for p in args.profiles.split(",") if p.strip()]
    for p in profiles:
        if p not in ("debug", "release"):
            raise ValueError(f"Unsupported profile '{p}'; expected 'debug' or 'release'")

    suites = [s.strip() for s in args.suites.split(",") if s.strip()]
    worker_counts = parse_int_list(args.workers)

    scenarios: list[tuple[str, int | None, int | None, int | None]] = []
    if args.mode in ("all", "both", "default"):
        scenarios.append(("default", None, None, None))
    if args.mode in ("all", "both", "gc"):
        scenarios.append(
            (
                f"gc({args.gc_memory_cap // (1024 * 1024)}MiB,r={args.gc_initial_ratio})",
                args.gc_memory_cap,
                None,
                args.gc_initial_ratio,
            )
        )
    if args.mode in ("all", "cache"):
        scenarios.append(
            (
                f"cache(tr={args.cache_table_ratio},r={args.gc_initial_ratio})",
                None,
                args.cache_table_ratio,
                args.gc_initial_ratio,
            )
        )

    binaries_by_profile: dict[str, dict[str, Path]] = {}
    for profile in profiles:
        print(f"Preparing {profile} test binaries...", flush=True)
        binaries_by_profile[profile] = discover_test_binaries(args.cargo, profile, set(suites))

    jobs: list[StressJob] = []
    for profile in profiles:
        for scenario_name, mem_cap, table_ratio, init_ratio in scenarios:
            for workers in worker_counts:
                for iteration in range(1, args.repeats + 1):
                    for suite in suites:
                        jobs.append(
                            StressJob(
                                profile=profile,
                                suite=suite,
                                binary=binaries_by_profile[profile][suite],
                                scenario=scenario_name,
                                iteration=iteration,
                                workers=workers,
                                memory_cap=mem_cap,
                                table_ratio=table_ratio,
                                initial_ratio=init_ratio,
                                test_threads=args.test_threads,
                                timeout_secs=args.timeout,
                            )
                        )

    print(
        f"Running {len(jobs)} stress jobs with concurrency={args.concurrency}, "
        f"test_threads={args.test_threads}...",
        flush=True,
    )
    overall_start = time.monotonic()
    failures: list[JobResult] = []
    completed = 0

    with concurrent.futures.ThreadPoolExecutor(max_workers=args.concurrency) as pool:
        future_to_job = {pool.submit(run_job, job): job for job in jobs}
        for fut in concurrent.futures.as_completed(future_to_job):
            res = fut.result()
            completed += 1
            j = res.job
            status = "PASS" if res.ok else ("TIMEOUT" if res.timed_out else f"FAIL(rc={res.returncode})")
            print(
                f"[{completed:>{len(str(len(jobs)))}}/{len(jobs)}] "
                f"{status:12} {j.profile:7} {j.scenario:18} w={j.workers} iter={j.iteration} "
                f"{j.suite:24} ({res.duration_secs:.2f}s)",
                flush=True,
            )
            if not res.ok:
                failures.append(res)
                if res.output_tail:
                    print("  --- output tail ---", flush=True)
                    for line in res.output_tail.splitlines():
                        print(f"  {line}", flush=True)
                    print("  -------------------", flush=True)

    total_secs = time.monotonic() - overall_start
    print(
        f"\nCompleted {len(jobs)} jobs in {total_secs:.2f}s: "
        f"{len(jobs) - len(failures)} passed, {len(failures)} failed.",
        flush=True,
    )
    return 0 if not failures else 1


if __name__ == "__main__":
    raise SystemExit(main())
