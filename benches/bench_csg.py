#!/usr/bin/env python3
"""Sequential CSG thesis benchmark runner for Rust (`prismulti`) and Java PRISM-games.

Executes `prismulti` (`Rust-MT` and `Rust-1T`) and/or Java PRISM's unmodified
`csgBenchmarks` scripts strictly sequentially (zero concurrent overlap), records
phase timings, end-to-end wall time, OS-kernel peak RSS, and numerical results
into PRISM-compatible CSV files, and runs `compare_csg_results.py` when both
engines' CSVs are available.
"""

from __future__ import annotations

import argparse
import csv
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from statistics import mean, stdev

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from compare_csg_results import generate_comparison_report
from csg_benchmarks import (
    CSG_CHECK_BENCHMARKS,
    CSG_CONSTRUCTION_BENCHMARKS,
    PRISM_CONSTRUCTION_GROUPS,
    CsgCheckBenchmark,
    CsgConstructionBenchmark,
)

ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")

PRISMULTI_MODES: dict[str, tuple[str, bool]] = {
    # mode_label -> (PRISM_SYLVAN_WORKERS, parallel_lp)
    "Rust-MT": ("0", True),
    "Rust-1T": ("1", False),
}

MODE_ALIASES: dict[str, str] = {
    "mt": "Rust-MT",
    "rust-mt": "Rust-MT",
    "st": "Rust-1T",
    "1t": "Rust-1T",
    "rust-1t": "Rust-1T",
}


@dataclass(frozen=True)
class ProcessRunResult:
    returncode: int
    stdout: str
    stderr: str
    wall_secs: float
    max_rss_kb: int
    timed_out: bool


@dataclass
class CheckResultRow:
    name: str
    mode: str
    prop_index: int
    constants: str
    results: list[float]
    num_states: int | None
    num_transitions: int | None
    construction_time_avg: float | None
    construction_time_std: float | None
    precomp_time_avg: float | None
    check_time_avg: float | None
    check_time_std: float | None
    wall_time_avg: float | None
    wall_time_std: float | None
    max_memory_kb_avg: int | None
    max_memory_kb_std: float | None
    runs: int
    error: str


@dataclass
class ConstructionResultRow:
    name: str
    mode: str
    constants: str
    num_states: int | None
    num_transitions: int | None
    num_nodes: int | None
    construction_time_avg: float | None
    construction_time_std: float | None
    wall_time_avg: float | None
    wall_time_std: float | None
    max_memory_kb_avg: int | None
    max_memory_kb_std: float | None
    runs: int
    error: str


def strip_ansi(text: str) -> str:
    return ANSI_RE.sub("", text)


def run_subprocess_with_rusage(
    argv: list[str],
    *,
    env: dict[str, str],
    cwd: Path,
    timeout_secs: int,
) -> ProcessRunResult:
    """Runs a child process and captures exact kernel `ru_maxrss` via `os.wait4`.

    Uses anonymous temporary files for stdout/stderr so large outputs can never
    deadlock the pipe buffer before `wait4` returns.
    """
    with (
        tempfile.TemporaryFile(mode="w+b") as out_f,
        tempfile.TemporaryFile(mode="w+b") as err_f,
    ):
        timed_out = False
        t0 = time.perf_counter()
        proc = subprocess.Popen(
            argv,
            stdout=out_f,
            stderr=err_f,
            env=env,
            cwd=cwd,
        )

        def on_timeout() -> None:
            nonlocal timed_out
            timed_out = True
            try:
                proc.kill()
            except OSError:
                pass

        timer = threading.Timer(timeout_secs, on_timeout)
        timer.daemon = True
        timer.start()
        try:
            _, status, rusage = os.wait4(proc.pid, 0)
            returncode = os.waitstatus_to_exitcode(status)
            # Mark reaped so Popen.__del__ does not warn or re-wait.
            proc.returncode = returncode
        finally:
            timer.cancel()

        wall_secs = time.perf_counter() - t0
        out_f.seek(0)
        err_f.seek(0)
        stdout = out_f.read().decode("utf-8", errors="replace")
        stderr = err_f.read().decode("utf-8", errors="replace")

        # macOS reports `ru_maxrss` in bytes; Linux reports KiB.
        raw_rss = int(rusage.ru_maxrss)
        max_rss_kb = raw_rss // 1024 if sys.platform == "darwin" else raw_rss

        return ProcessRunResult(
            returncode=returncode,
            stdout=stdout,
            stderr=stderr,
            wall_secs=wall_secs,
            max_rss_kb=max_rss_kb,
            timed_out=timed_out,
        )


def parse_prismulti_output(
    output: str, prop_index: int | None
) -> dict[str, int | float | list[float]]:
    clean = strip_ansi(output)
    metrics: dict[str, int | float | list[float]] = {}

    if m := re.search(r"Reachable states:\s+(\d+)", clean):
        metrics["num_states"] = int(m.group(1))
    if m := re.search(r"Num Nodes ADD:\s+(\d+)", clean):
        metrics["num_nodes"] = int(m.group(1))
    if m := re.search(r"Transitions\(minterms\):\s+(\d+)", clean):
        metrics["num_transitions"] = int(m.group(1))
    if m := re.search(r"Model construction time:\s+([\d.eE+-]+)\s+seconds?", clean):
        metrics["construction_time"] = float(m.group(1))

    precomp_matches = [
        float(m.group(1))
        for m in re.finditer(r"Precomputation time:\s+([\d.eE+-]+)\s+seconds?", clean)
    ]
    metrics["precomp_time"] = sum(precomp_matches) if precomp_matches else 0.0

    check_matches = [
        float(m.group(1))
        for m in re.finditer(r"Model checking time:\s+([\d.eE+-]+)\s+seconds?", clean)
    ]
    if check_matches:
        metrics["check_time"] = sum(check_matches)

    if prop_index is not None:
        val_re = re.compile(
            rf"^\s*{prop_index}\.\s+.*?=\s*([-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?|inf)\s*$",
            re.MULTILINE,
        )
        results = [float(m.group(1)) for m in val_re.finditer(clean)]
        if results:
            metrics["results"] = results

    return metrics


def resolve_prismulti_modes(raw: str) -> list[str]:
    modes: list[str] = []
    for token in raw.split(","):
        key = token.strip().lower()
        if not key:
            continue
        canonical = MODE_ALIASES.get(key)
        if canonical is None:
            raise ValueError(
                f"Unknown prismulti mode '{token}'. Expected comma-separated values from: mt, st."
            )
        if canonical not in modes:
            modes.append(canonical)
    if not modes:
        raise ValueError("At least one prismulti mode must be selected.")
    return modes


def ensure_release_binary(binary_path: Path, skip_build: bool) -> None:
    if not skip_build:
        print("Building prismulti release binary (`cargo build --release`)...")
        subprocess.run(["cargo", "build", "--release"], cwd=REPO_ROOT, check=True)
    if not binary_path.exists():
        raise FileNotFoundError(f"Expected prismulti binary at {binary_path}")


def run_prismulti_check_case(
    bench: CsgCheckBenchmark,
    *,
    mode: str,
    binary_path: Path,
    runs: int,
    epsilon: float,
    memory_cap: int,
    timeout_secs: int,
    verify: bool,
    verbose: bool,
) -> CheckResultRow:
    workers, parallel_lp = PRISMULTI_MODES[mode]
    argv = bench.prismulti_args(
        str(binary_path),
        epsilon=epsilon,
        parallel_lp=parallel_lp,
        verify=verify,
    )
    env = dict(os.environ)
    env["PRISM_SYLVAN_WORKERS"] = workers
    env["PRISM_SYLVAN_MEMORY_CAP"] = str(memory_cap)

    if verbose:
        print(
            f"  [{mode}] PRISM_SYLVAN_WORKERS={workers} "
            f"PRISM_SYLVAN_MEMORY_CAP={memory_cap} {shlex.join(argv)}"
        )

    constr_times: list[float] = []
    precomp_times: list[float] = []
    check_times: list[float] = []
    wall_times: list[float] = []
    rss_values: list[int] = []
    last_metrics: dict[str, int | float | list[float]] = {}
    error = ""

    for run_idx in range(1, runs + 1):
        if verbose:
            print(f"    Run {run_idx}/{runs}...", end="", flush=True)
        res = run_subprocess_with_rusage(
            argv, env=env, cwd=REPO_ROOT, timeout_secs=timeout_secs
        )
        if res.timed_out:
            error = f"Timed out ({timeout_secs}s)"
            if verbose:
                print(f" TIMEOUT ({timeout_secs}s)")
            break
        if res.returncode != 0:
            snippet = (res.stderr or res.stdout).strip().splitlines()
            tail = snippet[-1][:140] if snippet else ""
            error = f"Exit code {res.returncode}" + (f": {tail}" if tail else "")
            if verbose:
                print(f" FAILED ({error})")
            break

        metrics = parse_prismulti_output(res.stdout, prop_index=bench.prop_index)
        if "results" not in metrics or "check_time" not in metrics:
            error = "Missing result or timing in prismulti output"
            if verbose:
                print(f" FAILED ({error})")
            break

        last_metrics = metrics
        c_t = float(metrics["construction_time"])  # type: ignore[arg-type]
        p_t = float(metrics["precomp_time"])  # type: ignore[arg-type]
        k_t = float(metrics["check_time"])  # type: ignore[arg-type]
        constr_times.append(c_t)
        precomp_times.append(p_t)
        check_times.append(k_t)
        wall_times.append(res.wall_secs)
        rss_values.append(res.max_rss_kb)

        if verbose:
            val_list = metrics["results"]
            val_str = (
                f"{val_list[0]:.9g}"
                if isinstance(val_list, list) and val_list
                else "?"
            )
            print(
                f" done (total={c_t + k_t:.3f}s, wall={res.wall_secs:.3f}s, "
                f"rss={res.max_rss_kb / 1024.0:.1f} MB, res={val_str})"
            )

    raw_results = last_metrics.get("results")
    results_list = raw_results if isinstance(raw_results, list) else []
    raw_states = last_metrics.get("num_states")
    raw_trans = last_metrics.get("num_transitions")

    return CheckResultRow(
        name=bench.name,
        mode=mode,
        prop_index=bench.prop_index,
        constants=bench.prism_constants_str() or "none",
        results=results_list,
        num_states=raw_states if isinstance(raw_states, int) else None,
        num_transitions=raw_trans if isinstance(raw_trans, int) else None,
        construction_time_avg=mean(constr_times) if constr_times else None,
        construction_time_std=stdev(constr_times) if len(constr_times) > 1 else None,
        precomp_time_avg=mean(precomp_times) if precomp_times else None,
        check_time_avg=mean(check_times) if check_times else None,
        check_time_std=stdev(check_times) if len(check_times) > 1 else None,
        wall_time_avg=mean(wall_times) if wall_times else None,
        wall_time_std=stdev(wall_times) if len(wall_times) > 1 else None,
        max_memory_kb_avg=int(round(mean(rss_values))) if rss_values else None,
        max_memory_kb_std=stdev(rss_values) if len(rss_values) > 1 else None,
        runs=len(check_times),
        error=error,
    )


def run_prismulti_construction_case(
    bench: CsgConstructionBenchmark,
    *,
    mode: str,
    binary_path: Path,
    runs: int,
    memory_cap: int,
    timeout_secs: int,
    verbose: bool,
) -> ConstructionResultRow:
    workers, _ = PRISMULTI_MODES[mode]
    argv = bench.prismulti_args(str(binary_path))
    env = dict(os.environ)
    env["PRISM_SYLVAN_WORKERS"] = workers
    env["PRISM_SYLVAN_MEMORY_CAP"] = str(memory_cap)

    if verbose:
        print(
            f"  [{mode}] PRISM_SYLVAN_WORKERS={workers} "
            f"PRISM_SYLVAN_MEMORY_CAP={memory_cap} {shlex.join(argv)}"
        )

    constr_times: list[float] = []
    wall_times: list[float] = []
    rss_values: list[int] = []
    last_metrics: dict[str, int | float | list[float]] = {}
    error = ""

    for run_idx in range(1, runs + 1):
        if verbose:
            print(f"    Run {run_idx}/{runs}...", end="", flush=True)
        res = run_subprocess_with_rusage(
            argv, env=env, cwd=REPO_ROOT, timeout_secs=timeout_secs
        )
        if res.timed_out:
            error = f"Timed out ({timeout_secs}s)"
            if verbose:
                print(f" TIMEOUT ({timeout_secs}s)")
            break
        if res.returncode != 0:
            snippet = (res.stderr or res.stdout).strip().splitlines()
            tail = snippet[-1][:140] if snippet else ""
            error = f"Exit code {res.returncode}" + (f": {tail}" if tail else "")
            if verbose:
                print(f" FAILED ({error})")
            break

        metrics = parse_prismulti_output(res.stdout, prop_index=None)
        if "construction_time" not in metrics:
            error = "Missing construction time in prismulti output"
            if verbose:
                print(f" FAILED ({error})")
            break

        last_metrics = metrics
        c_t = float(metrics["construction_time"])  # type: ignore[arg-type]
        constr_times.append(c_t)
        wall_times.append(res.wall_secs)
        rss_values.append(res.max_rss_kb)

        if verbose:
            print(
                f" done (constr={c_t:.3f}s, wall={res.wall_secs:.3f}s, "
                f"rss={res.max_rss_kb / 1024.0:.1f} MB)"
            )

    raw_states = last_metrics.get("num_states")
    raw_trans = last_metrics.get("num_transitions")
    raw_nodes = last_metrics.get("num_nodes")

    return ConstructionResultRow(
        name=bench.name,
        mode=mode,
        constants=bench.constants_str() or "none",
        num_states=raw_states if isinstance(raw_states, int) else None,
        num_transitions=raw_trans if isinstance(raw_trans, int) else None,
        num_nodes=raw_nodes if isinstance(raw_nodes, int) else None,
        construction_time_avg=mean(constr_times) if constr_times else None,
        construction_time_std=stdev(constr_times) if len(constr_times) > 1 else None,
        wall_time_avg=mean(wall_times) if wall_times else None,
        wall_time_std=stdev(wall_times) if len(wall_times) > 1 else None,
        max_memory_kb_avg=int(round(mean(rss_values))) if rss_values else None,
        max_memory_kb_std=stdev(rss_values) if len(rss_values) > 1 else None,
        runs=len(constr_times),
        error=error,
    )


def export_check_csv(rows: list[CheckResultRow], path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(
            [
                "Name",
                "Mode",
                "Prop",
                "Constants",
                "Results",
                "States",
                "Transitions",
                "ConstructionTimeAvg",
                "ConstructionTimeStd",
                "PrecompTime",
                "CheckTimeAvg",
                "CheckTimeStd",
                "WallTimeAvg",
                "WallTimeStd",
                "Max_Memory_KB",
                "Max_Memory_KB_Std",
                "Runs",
                "Error",
            ]
        )
        for r in rows:
            writer.writerow(
                [
                    r.name,
                    r.mode,
                    r.prop_index,
                    r.constants,
                    ";".join(repr(v) for v in r.results),
                    "" if r.num_states is None else r.num_states,
                    "" if r.num_transitions is None else r.num_transitions,
                    "" if r.construction_time_avg is None else r.construction_time_avg,
                    "" if r.construction_time_std is None else r.construction_time_std,
                    "" if r.precomp_time_avg is None else r.precomp_time_avg,
                    "" if r.check_time_avg is None else r.check_time_avg,
                    "" if r.check_time_std is None else r.check_time_std,
                    "" if r.wall_time_avg is None else r.wall_time_avg,
                    "" if r.wall_time_std is None else r.wall_time_std,
                    "" if r.max_memory_kb_avg is None else r.max_memory_kb_avg,
                    "" if r.max_memory_kb_std is None else r.max_memory_kb_std,
                    r.runs,
                    r.error,
                ]
            )
    print(f"Wrote prismulti check CSV: {path}")


def export_construction_csv(rows: list[ConstructionResultRow], path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(
            [
                "Name",
                "Mode",
                "Constants",
                "States",
                "Transitions",
                "Trans_Matrix_Nodes",
                "Construction_Time_Avg",
                "Construction_Time_Std",
                "WallTimeAvg",
                "WallTimeStd",
                "Max_Memory_KB",
                "Max_Memory_KB_Std",
                "Runs",
                "Error",
            ]
        )
        for r in rows:
            writer.writerow(
                [
                    r.name,
                    r.mode,
                    r.constants,
                    "" if r.num_states is None else r.num_states,
                    "" if r.num_transitions is None else r.num_transitions,
                    "" if r.num_nodes is None else r.num_nodes,
                    "" if r.construction_time_avg is None else r.construction_time_avg,
                    "" if r.construction_time_std is None else r.construction_time_std,
                    "" if r.wall_time_avg is None else r.wall_time_avg,
                    "" if r.wall_time_std is None else r.wall_time_std,
                    "" if r.max_memory_kb_avg is None else r.max_memory_kb_avg,
                    "" if r.max_memory_kb_std is None else r.max_memory_kb_std,
                    r.runs,
                    r.error,
                ]
            )
    print(f"Wrote prismulti construction CSV: {path}")


def build_prism_command(
    *,
    prism_repo: Path,
    module: str,
    runs: int,
    out_csv: Path,
    filters: list[str] | None,
    extra_args: list[str],
    use_nix: bool,
) -> list[str]:
    py_cmd = [
        "python3",
        "-m",
        module,
        "-v",
        "-r",
        str(runs),
        "--csv",
        str(out_csv.resolve()),
    ]
    py_cmd.extend(extra_args)
    if filters:
        py_cmd.append("-b")
        py_cmd.extend(filters)

    if use_nix:
        if shutil.which("nix") is None:
            raise FileNotFoundError(
                "`nix` not found on PATH; pass --no-nix-prism if running inside PRISM's dev shell."
            )
        return ["nix", "develop", str(prism_repo.resolve()), "-c", *py_cmd]
    return py_cmd


def run_prism_benchmarks(
    *,
    prism_repo: Path,
    suite: str,
    runs: int,
    prism_modes: list[str],
    prism_construction_modes: list[str],
    filters: list[str] | None,
    out_dir: Path,
    use_nix: bool,
) -> None:
    if not prism_repo.is_dir():
        raise FileNotFoundError(f"PRISM repository not found at {prism_repo}")
    prism_bin = prism_repo / "prism" / "bin" / "prism"
    if not prism_bin.exists():
        raise FileNotFoundError(
            f"PRISM binary not found at {prism_bin}. Build it first with `make -C prism -j8`."
        )

    out_dir.mkdir(parents=True, exist_ok=True)

    if suite in ("check", "all"):
        out_csv = out_dir / "prism_check.csv"
        cmd = build_prism_command(
            prism_repo=prism_repo,
            module="csgBenchmarks.bench_csg_model_check",
            runs=runs,
            out_csv=out_csv,
            filters=filters,
            extra_args=["-m", *prism_modes],
            use_nix=use_nix,
        )
        print(f"\n=== Running Java PRISM Model-Checking Suite ===\n  {shlex.join(cmd)}")
        subprocess.run(cmd, cwd=prism_repo, check=True)

    if suite in ("construction", "all"):
        out_csv = out_dir / "prism_construction.csv"
        extra: list[str] = []
        mode_set = {m.lower() for m in prism_construction_modes}
        if mode_set == {"mtbdd"}:
            extra.append("--mtbdd-only")
        elif mode_set == {"explicit"}:
            extra.append("--explicit-only")
        elif mode_set != {"mtbdd", "explicit"}:
            raise ValueError(
                f"Invalid --prism-construction-modes {prism_construction_modes}; "
                "expected subset of: MTBDD, Explicit."
            )

        # Exclude User Centric unless explicitly filtered by the user.
        constr_filters = filters if filters else list(PRISM_CONSTRUCTION_GROUPS)
        cmd = build_prism_command(
            prism_repo=prism_repo,
            module="csgBenchmarks.bench_csg_model_construction",
            runs=runs,
            out_csv=out_csv,
            filters=constr_filters,
            extra_args=extra,
            use_nix=use_nix,
        )
        print(
            f"\n=== Running Java PRISM Model-Construction Suite ===\n  {shlex.join(cmd)}"
        )
        subprocess.run(cmd, cwd=prism_repo, check=True)


def filter_check_cases(filters: list[str] | None) -> list[CsgCheckBenchmark]:
    if not filters:
        return list(CSG_CHECK_BENCHMARKS)
    return [
        b
        for b in CSG_CHECK_BENCHMARKS
        if any(f.lower() in b.name.lower() for f in filters)
    ]


def filter_construction_cases(
    filters: list[str] | None,
) -> list[CsgConstructionBenchmark]:
    if not filters:
        return list(CSG_CONSTRUCTION_BENCHMARKS)
    return [
        b
        for b in CSG_CONSTRUCTION_BENCHMARKS
        if any(f.lower() in b.name.lower() for f in filters)
    ]


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run thesis CSG benchmarks for prismulti and/or Java PRISM-games sequentially.",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    parser.add_argument(
        "--suite",
        choices=("check", "construction", "all"),
        default="all",
        help="Which thesis benchmark suite(s) to execute.",
    )
    parser.add_argument(
        "--engine",
        choices=("prismulti", "prism", "both"),
        default="prismulti",
        help=(
            "Which engine(s) to run. 'both' runs all prismulti cases to completion, "
            "pauses for cooldown, then runs Java PRISM's unmodified scripts sequentially."
        ),
    )
    parser.add_argument(
        "--binary",
        default="target/release/prismulti",
        help="Path to prismulti release binary.",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Skip `cargo build --release` before running prismulti.",
    )
    parser.add_argument(
        "--prismulti-modes",
        default="mt,st",
        help="Comma-separated prismulti modes to run: mt (Rust-MT), st (Rust-1T).",
    )
    parser.add_argument(
        "--epsilon",
        type=float,
        default=1e-6,
        help="Sup-norm convergence tolerance passed to prismulti (1e-6 matches PRISM default).",
    )
    parser.add_argument(
        "--memory-cap",
        type=int,
        default=1 << 30,
        help="PRISM_SYLVAN_MEMORY_CAP in bytes (default 1 GiB, matching PRISM's CUDD cap).",
    )
    parser.add_argument(
        "--verify",
        action="store_true",
        help="Pass --verify to prismulti (off by default during timed runs to match PRISM).",
    )
    parser.add_argument(
        "--prism-repo",
        default="../PrismSymbolicConcurrentStochasticGames",
        help="Path to local PrismSymbolicConcurrentStochasticGames repository.",
    )
    parser.add_argument(
        "--prism-modes",
        nargs="+",
        default=["MTBDD", "Exp w Cache"],
        help="PRISM model-checking modes passed to bench_csg_model_check -m.",
    )
    parser.add_argument(
        "--prism-construction-modes",
        nargs="+",
        default=["MTBDD"],
        help="PRISM construction modes (MTBDD, Explicit).",
    )
    parser.add_argument(
        "--no-nix-prism",
        action="store_true",
        help="Run PRISM's python script directly instead of wrapping in `nix develop`.",
    )
    parser.add_argument(
        "--runs",
        type=int,
        default=3,
        help="Number of runs per benchmark for averaging (thesis default: 3).",
    )
    parser.add_argument(
        "--timeout",
        type=int,
        default=600,
        help="Per-run timeout in seconds for prismulti (matches PRISM's 600s default).",
    )
    parser.add_argument(
        "--cooldown",
        type=int,
        default=3,
        help="Seconds to pause between prismulti and PRISM phases when --engine both.",
    )
    parser.add_argument(
        "--filter",
        nargs="+",
        help="Run only benchmarks whose names contain one of these substrings.",
    )
    parser.add_argument(
        "--out-dir",
        default="target/csg_benchmarks",
        help="Output directory for CSVs and comparison report.",
    )
    parser.add_argument(
        "-q",
        "--quiet",
        action="store_true",
        help="Suppress per-run progress output.",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    verbose = not args.quiet
    out_dir = Path(args.out_dir)
    if not out_dir.is_absolute():
        out_dir = REPO_ROOT / out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    prismulti_modes = resolve_prismulti_modes(args.prismulti_modes)

    if args.engine in ("prismulti", "both"):
        binary_path = Path(args.binary)
        if not binary_path.is_absolute():
            binary_path = REPO_ROOT / binary_path
        ensure_release_binary(binary_path, skip_build=args.skip_build)

        if args.suite in ("check", "all"):
            cases = filter_check_cases(args.filter)
            if not cases:
                print("No CSG model-checking benchmarks matched --filter.")
                return 1
            print(
                f"\n=== Running prismulti CSG Model-Checking Suite "
                f"({len(cases)} case(s), {args.runs} run(s), modes={prismulti_modes}, "
                f"epsilon={args.epsilon:g}) ==="
            )
            check_rows: list[CheckResultRow] = []
            # Run each mode completely sequentially per case (still zero overlap).
            for idx, bench in enumerate(cases, 1):
                print(f"\n[{idx}/{len(cases)}] {bench.name}")
                for mode in prismulti_modes:
                    check_rows.append(
                        run_prismulti_check_case(
                            bench,
                            mode=mode,
                            binary_path=binary_path,
                            runs=args.runs,
                            epsilon=args.epsilon,
                            memory_cap=args.memory_cap,
                            timeout_secs=args.timeout,
                            verify=args.verify,
                            verbose=verbose,
                        )
                    )
            export_check_csv(check_rows, out_dir / "prismulti_check.csv")

        if args.suite in ("construction", "all"):
            constr_cases = filter_construction_cases(args.filter)
            if not constr_cases:
                print("No CSG construction benchmarks matched --filter.")
                return 1
            print(
                f"\n=== Running prismulti CSG Model-Construction Suite "
                f"({len(constr_cases)} case(s), {args.runs} run(s), modes={prismulti_modes}) ==="
            )
            constr_rows: list[ConstructionResultRow] = []
            for idx, constr_bench in enumerate(constr_cases, 1):
                print(f"\n[{idx}/{len(constr_cases)}] {constr_bench.name}")
                for mode in prismulti_modes:
                    constr_rows.append(
                        run_prismulti_construction_case(
                            constr_bench,
                            mode=mode,
                            binary_path=binary_path,
                            runs=args.runs,
                            memory_cap=args.memory_cap,
                            timeout_secs=args.timeout,
                            verbose=verbose,
                        )
                    )
            export_construction_csv(constr_rows, out_dir / "prismulti_construction.csv")

    if args.engine == "both" and args.cooldown > 0:
        print(f"\nCooling down for {args.cooldown}s before starting Java PRISM...")
        time.sleep(args.cooldown)

    if args.engine in ("prism", "both"):
        prism_repo = Path(args.prism_repo)
        if not prism_repo.is_absolute():
            prism_repo = (REPO_ROOT / prism_repo).resolve()
        run_prism_benchmarks(
            prism_repo=prism_repo,
            suite=args.suite,
            runs=args.runs,
            prism_modes=args.prism_modes,
            prism_construction_modes=args.prism_construction_modes,
            filters=args.filter,
            out_dir=out_dir,
            use_nix=not args.no_nix_prism,
        )

    # Generate comparison report whenever any CSVs exist in out_dir.
    report_path = out_dir / "comparison.md"
    report = generate_comparison_report(
        rust_check_csv=out_dir / "prismulti_check.csv",
        prism_check_csv=out_dir / "prism_check.csv",
        rust_constr_csv=out_dir / "prismulti_construction.csv",
        prism_constr_csv=out_dir / "prism_construction.csv",
        epsilon=args.epsilon,
        memory_cap_bytes=args.memory_cap,
        runs=args.runs,
    )
    if report:
        report_path.write_text(report, encoding="utf-8")
        print(f"\n{report}")
        print(f"Saved comparison report to: {report_path}")

    return 0


if __name__ == "__main__":
    sys.exit(main())
