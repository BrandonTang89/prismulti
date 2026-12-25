#!/usr/bin/env python3
"""Merge and compare Rust (`prismulti`) and Java PRISM-games CSG benchmark CSVs.

Verifies numerical agreement across engines and generates Markdown comparison
tables matching Brandon Tang's thesis breakdown (Total Time, Peak RSS, Phase
Timings, Model Construction, and Speedup ratios).
"""

from __future__ import annotations

import argparse
import csv
import math
import os
import platform
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

CHECK_MODE_ORDER: tuple[str, ...] = (
    "Rust-MT",
    "Rust-1T",
    "MTBDD",
    "Exp w Cache",
    "Explicit",
)

CONSTR_MODE_ORDER: tuple[str, ...] = (
    "Rust-MT",
    "Rust-1T",
    "MTBDD",
    "Explicit",
)

RESULT_REL_TOL = 1e-4
RESULT_ABS_TOL = 1e-4


@dataclass
class CheckEntry:
    name: str
    mode: str
    prop: str
    constants: str
    results: list[float]
    states: int | None
    construction_time: float | None
    precomp_time: float | None
    check_time: float | None
    wall_time: float | None
    max_memory_kb: int | None
    error: str

    @property
    def total_time(self) -> float | None:
        if self.construction_time is not None and self.check_time is not None:
            return self.construction_time + self.check_time
        return None

    @property
    def quant_time(self) -> float | None:
        if self.check_time is not None and self.precomp_time is not None:
            return max(0.0, self.check_time - self.precomp_time)
        return self.check_time


@dataclass
class ConstructionEntry:
    name: str
    mode: str
    constants: str
    states: int | None
    nodes: int | None
    construction_time: float | None
    wall_time: float | None
    max_memory_kb: int | None
    error: str


def canonical_key(name: str) -> str:
    """Normalizes minor spacing differences (e.g. `Jamming 6:<<user>>`) for joins."""
    s = re.sub(r"\s*:\s*", ": ", name.strip())
    return re.sub(r"\s+", " ", s)


def parse_opt_float(raw: str | None) -> float | None:
    if raw is None or raw.strip() == "":
        return None
    return float(raw)


def parse_opt_int(raw: str | None) -> int | None:
    if raw is None or raw.strip() == "":
        return None
    return int(float(raw))


def parse_results(raw: str | None) -> list[float]:
    if raw is None or raw.strip() == "":
        return []
    return [float(tok) for tok in raw.split(";") if tok.strip()]


def load_check_csv(path: Path) -> list[CheckEntry]:
    if not path.exists():
        return []
    entries: list[CheckEntry] = []
    with path.open(newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            entries.append(
                CheckEntry(
                    name=(row.get("Name") or "").strip(),
                    mode=(row.get("Mode") or "").strip(),
                    prop=(row.get("Prop") or "").strip(),
                    constants=(row.get("Constants") or "").strip(),
                    results=parse_results(row.get("Results")),
                    states=parse_opt_int(row.get("States")),
                    construction_time=parse_opt_float(row.get("ConstructionTimeAvg")),
                    precomp_time=parse_opt_float(row.get("PrecompTime")),
                    check_time=parse_opt_float(row.get("CheckTimeAvg")),
                    wall_time=parse_opt_float(row.get("WallTimeAvg")),
                    max_memory_kb=parse_opt_int(row.get("Max_Memory_KB")),
                    error=(row.get("Error") or "").strip(),
                )
            )
    return entries


def load_construction_csv(path: Path) -> list[ConstructionEntry]:
    if not path.exists():
        return []
    entries: list[ConstructionEntry] = []
    with path.open(newline="", encoding="utf-8") as f:
        for row in csv.DictReader(f):
            entries.append(
                ConstructionEntry(
                    name=(row.get("Name") or "").strip(),
                    mode=(row.get("Mode") or "").strip(),
                    constants=(row.get("Constants") or "").strip(),
                    states=parse_opt_int(row.get("States")),
                    nodes=parse_opt_int(row.get("Trans_Matrix_Nodes")),
                    construction_time=parse_opt_float(row.get("Construction_Time_Avg")),
                    wall_time=parse_opt_float(row.get("WallTimeAvg")),
                    max_memory_kb=parse_opt_int(row.get("Max_Memory_KB")),
                    error=(row.get("Error") or "").strip(),
                )
            )
    return entries


def fmt_time(val: float | None, err: str = "") -> str:
    if err:
        return f"ERR ({err[:18]})"
    if val is None:
        return "—"
    return f"{val:.3f}s"


def fmt_mem(kb: int | None) -> str:
    if kb is None:
        return "—"
    return f"{kb / 1024.0:.1f}"


def fmt_speedup(baseline: float | None, candidate: float | None) -> str:
    if baseline is None or candidate is None or candidate <= 0.0:
        return "—"
    return f"{baseline / candidate:.2f}×"


def geomean(values: list[float]) -> float | None:
    positive = [v for v in values if v > 0.0 and math.isfinite(v)]
    if not positive:
        return None
    return math.exp(sum(math.log(v) for v in positive) / len(positive))


def results_agree(a: list[float], b: list[float]) -> bool:
    if len(a) != len(b) or not a:
        return False
    for x, y in zip(a, b):
        if math.isinf(x) and math.isinf(y):
            if (x > 0) != (y > 0):
                return False
            continue
        if not (math.isfinite(x) and math.isfinite(y)):
            return False
        scale = max(abs(x), abs(y), 1.0)
        if abs(x - y) > max(RESULT_ABS_TOL, RESULT_REL_TOL * scale):
            return False
    return True


def detect_cpu_label() -> str:
    if sys.platform == "darwin":
        try:
            out = subprocess.check_output(
                ["sysctl", "-n", "machdep.cpu.brand_string"],
                text=True,
                stderr=subprocess.DEVNULL,
            ).strip()
            if out:
                return out
        except Exception:
            pass
    return platform.processor() or platform.machine()


def detect_tool_version(cmd: list[str]) -> str:
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=5)
        line = (proc.stdout or proc.stderr).strip().splitlines()
        return line[0] if line else "unknown"
    except Exception:
        return "unavailable"


def render_markdown_table(headers: list[str], rows: list[list[str]]) -> list[str]:
    lines = [
        "| " + " | ".join(headers) + " |",
        "| " + " | ".join("---" for _ in headers) + " |",
    ]
    for row in rows:
        lines.append("| " + " | ".join(row) + " |")
    return lines


def generate_comparison_report(
    *,
    rust_check_csv: Path,
    prism_check_csv: Path,
    rust_constr_csv: Path,
    prism_constr_csv: Path,
    epsilon: float | None = None,
    memory_cap_bytes: int | None = None,
    runs: int | None = None,
) -> str:
    check_entries = load_check_csv(rust_check_csv) + load_check_csv(prism_check_csv)
    constr_entries = load_construction_csv(rust_constr_csv) + load_construction_csv(
        prism_constr_csv
    )
    if not check_entries and not constr_entries:
        return ""

    lines: list[str] = [
        "# CSG Thesis Benchmark Comparison: Rust (`prismulti`) vs. Java PRISM-games",
        "",
        "## Environment",
        f"- **Machine:** `{platform.system()} {platform.release()}` ({detect_cpu_label()}, {os.cpu_count() or '?'} logical cores)",
        f"- **rustc:** `{detect_tool_version(['rustc', '--version'])}`",
    ]
    if epsilon is not None:
        lines.append(f"- **prismulti `--epsilon`:** `{epsilon:g}` (PRISM default: `1e-6`)")
    if memory_cap_bytes is not None:
        lines.append(
            f"- **Memory cap:** `{memory_cap_bytes // (1024 * 1024)} MiB` Sylvan (PRISM default: 1024 MiB CUDD + 1024 MiB JVM)"
        )
    if runs is not None:
        lines.append(f"- **Methodology:** {runs} runs per case (mean reported)")
    lines.append("")

    if check_entries:
        # Group by canonical benchmark name, preserving insertion order.
        grouped_check: dict[str, dict[str, CheckEntry]] = {}
        display_names: dict[str, str] = {}
        present_modes: list[str] = []

        for e in check_entries:
            key = canonical_key(e.name)
            grouped_check.setdefault(key, {})[e.mode] = e
            display_names.setdefault(key, e.name)
            if e.mode not in present_modes:
                present_modes.append(e.mode)

        ordered_modes = [m for m in CHECK_MODE_ORDER if m in present_modes] + [
            m for m in present_modes if m not in CHECK_MODE_ORDER
        ]

        # 1. Cross-check numerical results.
        checked_pairs = 0
        mismatches: list[str] = []
        for key, mode_map in grouped_check.items():
            ref_mode = next(
                (m for m in ("MTBDD", "Exp w Cache", "Explicit") if m in mode_map and mode_map[m].results),
                None,
            )
            if ref_mode is None:
                continue
            ref_vals = mode_map[ref_mode].results
            for rust_mode in ("Rust-MT", "Rust-1T"):
                if rust_mode not in mode_map or not mode_map[rust_mode].results:
                    continue
                checked_pairs += 1
                if not results_agree(mode_map[rust_mode].results, ref_vals):
                    mismatches.append(
                        f"- `{display_names[key]}` ({rust_mode} vs {ref_mode}): "
                        f"Rust={mode_map[rust_mode].results}, PRISM={ref_vals}"
                    )

        lines.append("## Numerical Result Cross-Check")
        if checked_pairs == 0:
            lines.append("- Single-engine run (no cross-engine comparison yet).")
        elif not mismatches:
            lines.append(
                f"- **PASS:** All {checked_pairs} Rust vs. PRISM result pairs agree within `1e-4`."
            )
        else:
            lines.append(
                f"- **WARNING:** {len(mismatches)}/{checked_pairs} result mismatch(es) detected:"
            )
            lines.extend(mismatches)
        lines.append("")

        # 2. Main Model Checking Table (Total Time = Constr + Check, Peak RSS, Speedups).
        lines.append("## Model Checking: Total Time (`Constr + Check`) & Peak RSS")
        lines.append("")
        headers = ["Benchmark", "Args", "States"]
        for m in ordered_modes:
            headers.extend([f"{m} Total", f"{m} RSS (MB)"])
        show_mt_vs_mtbdd = "Rust-MT" in ordered_modes and "MTBDD" in ordered_modes
        show_st_vs_mtbdd = "Rust-1T" in ordered_modes and "MTBDD" in ordered_modes
        show_mt_vs_cache = "Rust-MT" in ordered_modes and "Exp w Cache" in ordered_modes
        if show_mt_vs_mtbdd:
            headers.append("MTBDD / Rust-MT")
        if show_st_vs_mtbdd:
            headers.append("MTBDD / Rust-1T")
        if show_mt_vs_cache:
            headers.append("ExpCache / Rust-MT")

        table_rows: list[list[str]] = []
        speedups_mt_mtbdd: list[float] = []
        speedups_st_mtbdd: list[float] = []
        speedups_mt_cache: list[float] = []

        for key, mode_map in grouped_check.items():
            sample = next(iter(mode_map.values()))
            states = next(
                (str(e.states) for e in mode_map.values() if e.states is not None),
                "—",
            )
            row = [display_names[key], sample.constants, states]
            for m in ordered_modes:
                entry = mode_map.get(m)
                if entry is None:
                    row.extend(["—", "—"])
                else:
                    row.extend(
                        [
                            fmt_time(entry.total_time, entry.error),
                            fmt_mem(entry.max_memory_kb),
                        ]
                    )

            mt_tot = mode_map["Rust-MT"].total_time if "Rust-MT" in mode_map else None
            st_tot = mode_map["Rust-1T"].total_time if "Rust-1T" in mode_map else None
            pr_mtbdd = mode_map["MTBDD"].total_time if "MTBDD" in mode_map else None
            pr_cache = (
                mode_map["Exp w Cache"].total_time if "Exp w Cache" in mode_map else None
            )

            if show_mt_vs_mtbdd:
                row.append(fmt_speedup(pr_mtbdd, mt_tot))
                if pr_mtbdd and mt_tot:
                    speedups_mt_mtbdd.append(pr_mtbdd / mt_tot)
            if show_st_vs_mtbdd:
                row.append(fmt_speedup(pr_mtbdd, st_tot))
                if pr_mtbdd and st_tot:
                    speedups_st_mtbdd.append(pr_mtbdd / st_tot)
            if show_mt_vs_cache:
                row.append(fmt_speedup(pr_cache, mt_tot))
                if pr_cache and mt_tot:
                    speedups_mt_cache.append(pr_cache / mt_tot)

            table_rows.append(row)

        lines.extend(render_markdown_table(headers, table_rows))
        lines.append("")

        gm_parts: list[str] = []
        if gm := geomean(speedups_mt_mtbdd):
            gm_parts.append(f"`PRISM MTBDD / Rust-MT` = **{gm:.2f}×**")
        if gm := geomean(speedups_st_mtbdd):
            gm_parts.append(f"`PRISM MTBDD / Rust-1T` = **{gm:.2f}×**")
        if gm := geomean(speedups_mt_cache):
            gm_parts.append(f"`PRISM Exp w Cache / Rust-MT` = **{gm:.2f}×**")
        if gm_parts:
            lines.append("**Geometric mean speedup:** " + " · ".join(gm_parts))
            lines.append("")

        # 3. Phase Breakdown Table (Constr / Qual / Quant / Wall).
        lines.append("## Model Checking: Phase Breakdown (`Constr / Qual / Quant`)")
        lines.append("")
        phase_headers = ["Benchmark", "Args"]
        for m in ordered_modes:
            phase_headers.append(f"{m} (C / Q / V)")
        phase_rows: list[list[str]] = []
        for key, mode_map in grouped_check.items():
            sample = next(iter(mode_map.values()))
            row = [display_names[key], sample.constants]
            for m in ordered_modes:
                entry = mode_map.get(m)
                if entry is None:
                    row.append("—")
                elif entry.error:
                    row.append(f"ERR ({entry.error[:18]})")
                else:
                    c_s = f"{entry.construction_time:.3f}" if entry.construction_time is not None else "—"
                    q_s = f"{entry.precomp_time:.3f}" if entry.precomp_time is not None else "—"
                    v_s = f"{entry.quant_time:.3f}" if entry.quant_time is not None else "—"
                    row.append(f"{c_s} / {q_s} / {v_s}")
            phase_rows.append(row)
        lines.extend(render_markdown_table(phase_headers, phase_rows))
        lines.append("")

    if constr_entries:
        grouped_constr: dict[str, dict[str, ConstructionEntry]] = {}
        constr_names: dict[str, str] = {}
        present_c_modes: list[str] = []

        for c_entry in constr_entries:
            key = canonical_key(c_entry.name)
            grouped_constr.setdefault(key, {})[c_entry.mode] = c_entry
            constr_names.setdefault(key, c_entry.name)
            if c_entry.mode not in present_c_modes:
                present_c_modes.append(c_entry.mode)

        ordered_c_modes = [m for m in CONSTR_MODE_ORDER if m in present_c_modes] + [
            m for m in present_c_modes if m not in CONSTR_MODE_ORDER
        ]

        lines.append("## Model Construction: Time (s), ADD Nodes & Peak RSS")
        lines.append("")
        c_headers = ["Benchmark", "Args", "States"]
        for m in ordered_c_modes:
            c_headers.extend([f"{m} Time", f"{m} Nodes", f"{m} RSS (MB)"])
        show_c_mt = "Rust-MT" in ordered_c_modes and "MTBDD" in ordered_c_modes
        show_c_st = "Rust-1T" in ordered_c_modes and "MTBDD" in ordered_c_modes
        if show_c_mt:
            c_headers.append("MTBDD / Rust-MT")
        if show_c_st:
            c_headers.append("MTBDD / Rust-1T")

        c_rows: list[list[str]] = []
        c_speedups_mt: list[float] = []
        c_speedups_st: list[float] = []

        for key, c_mode_map in grouped_constr.items():
            c_sample = next(iter(c_mode_map.values()))
            states = next(
                (str(e.states) for e in c_mode_map.values() if e.states is not None),
                "—",
            )
            row = [constr_names[key], c_sample.constants, states]
            for m in ordered_c_modes:
                opt_c_entry = c_mode_map.get(m)
                if opt_c_entry is None:
                    row.extend(["—", "—", "—"])
                else:
                    row.extend(
                        [
                            fmt_time(opt_c_entry.construction_time, opt_c_entry.error),
                            "—" if opt_c_entry.nodes is None else str(opt_c_entry.nodes),
                            fmt_mem(opt_c_entry.max_memory_kb),
                        ]
                    )

            mt_t = (
                c_mode_map["Rust-MT"].construction_time
                if "Rust-MT" in c_mode_map
                else None
            )
            st_t = (
                c_mode_map["Rust-1T"].construction_time
                if "Rust-1T" in c_mode_map
                else None
            )
            pr_t = (
                c_mode_map["MTBDD"].construction_time if "MTBDD" in c_mode_map else None
            )
            if show_c_mt:
                row.append(fmt_speedup(pr_t, mt_t))
                if pr_t and mt_t:
                    c_speedups_mt.append(pr_t / mt_t)
            if show_c_st:
                row.append(fmt_speedup(pr_t, st_t))
                if pr_t and st_t:
                    c_speedups_st.append(pr_t / st_t)
            c_rows.append(row)

        lines.extend(render_markdown_table(c_headers, c_rows))
        lines.append("")

        c_gm_parts: list[str] = []
        if gm := geomean(c_speedups_mt):
            c_gm_parts.append(f"`PRISM MTBDD / Rust-MT` = **{gm:.2f}×**")
        if gm := geomean(c_speedups_st):
            c_gm_parts.append(f"`PRISM MTBDD / Rust-1T` = **{gm:.2f}×**")
        if c_gm_parts:
            lines.append("**Geometric mean construction speedup:** " + " · ".join(c_gm_parts))
            lines.append("")

    return "\n".join(lines) + "\n"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Compare Rust (prismulti) and Java PRISM-games CSG benchmark CSVs.",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    parser.add_argument(
        "--dir",
        default="target/csg_benchmarks",
        help="Directory containing prismulti_*.csv and prism_*.csv files.",
    )
    parser.add_argument("--rust-check-csv", type=Path, default=None)
    parser.add_argument("--prism-check-csv", type=Path, default=None)
    parser.add_argument("--rust-constr-csv", type=Path, default=None)
    parser.add_argument("--prism-constr-csv", type=Path, default=None)
    parser.add_argument(
        "--out",
        type=Path,
        default=None,
        help="Output Markdown path (defaults to <dir>/comparison.md).",
    )
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    base = Path(args.dir)
    rust_check = args.rust_check_csv or (base / "prismulti_check.csv")
    prism_check = args.prism_check_csv or (base / "prism_check.csv")
    rust_constr = args.rust_constr_csv or (base / "prismulti_construction.csv")
    prism_constr = args.prism_constr_csv or (base / "prism_construction.csv")

    report = generate_comparison_report(
        rust_check_csv=rust_check,
        prism_check_csv=prism_check,
        rust_constr_csv=rust_constr,
        prism_constr_csv=prism_constr,
    )
    if not report:
        print(f"No benchmark CSV files found under {base}", file=sys.stderr)
        return 1

    out_path = args.out or (base / "comparison.md")
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(report, encoding="utf-8")
    print(report)
    print(f"Saved comparison report to: {out_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
