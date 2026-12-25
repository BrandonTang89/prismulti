"""Thesis CSG benchmark definitions (Brandon Tang, Chapter 6: Tables 6.2 & 6.4).

Canonical benchmark names and parameter sets match
`PrismSymbolicConcurrentStochasticGames/csgBenchmarks/bench_def_model_check.py`
and `bench_def_model_construction.py` verbatim so Rust (`prismulti`) and Java
PRISM CSV outputs join 1-to-1.
"""

from __future__ import annotations

from dataclasses import dataclass, field


def format_constants(constants: dict[str, int | float]) -> str:
    if not constants:
        return ""
    return ",".join(f"{k}={v}" for k, v in constants.items())


@dataclass(frozen=True)
class CsgCheckBenchmark:
    """One model-checking case study from Thesis Table 6.4."""

    name: str
    model_path: str
    prop_path: str
    prop_index: int
    constants: dict[str, int | float] = field(default_factory=dict)
    # Extra constants declared in the `.prop` file but unused by `prop_index`
    # (e.g., `const int k;` in `robot_coordination2.prop`).
    extra_prismulti_constants: dict[str, int | float] = field(default_factory=dict)

    def prism_constants_str(self) -> str:
        return format_constants(self.constants)

    def prismulti_constants_str(self) -> str:
        merged: dict[str, int | float] = dict(self.constants)
        merged.update(self.extra_prismulti_constants)
        return format_constants(merged)

    def prismulti_args(
        self,
        binary_path: str,
        epsilon: float | None = None,
        parallel_lp: bool = True,
        verify: bool = False,
    ) -> list[str]:
        args = [
            binary_path,
            "--model-type",
            "csg",
            "--model",
            self.model_path,
            "--prop-file",
            self.prop_path,
            "--props",
            str(self.prop_index),
        ]
        consts = self.prismulti_constants_str()
        if consts:
            args.extend(["--const", consts])
        if epsilon is not None:
            args.extend(["--epsilon", f"{epsilon:g}"])
        if not parallel_lp:
            args.append("--no-parallel-lp")
        if verify:
            args.append("--verify")
        return args


@dataclass(frozen=True)
class CsgConstructionBenchmark:
    """One model-construction case study from Thesis Table 6.2."""

    name: str
    model_path: str
    constants: dict[str, int | float] = field(default_factory=dict)

    def constants_str(self) -> str:
        return format_constants(self.constants)

    def prismulti_args(self, binary_path: str) -> list[str]:
        args = [
            binary_path,
            "--model-type",
            "csg",
            "--model",
            self.model_path,
        ]
        consts = self.constants_str()
        if consts:
            args.extend(["--const", consts])
        return args


# Exact 19 LP-based model-checking benchmarks from Thesis Table 6.4 / bench_def_model_check.py.
CSG_CHECK_BENCHMARKS: tuple[CsgCheckBenchmark, ...] = (
    CsgCheckBenchmark(
        name="Jamming 4: <<user>> Pmax=? [ F sent>=slots/2 ] (Small)",
        model_path="tests/csg/jamming4.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=1,
        constants={"slots": 10},
    ),
    CsgCheckBenchmark(
        name="Jamming 4: <<user>> Pmax=? [ F sent>=slots/2 ] (Medium)",
        model_path="tests/csg/jamming4.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=1,
        constants={"slots": 23},
    ),
    CsgCheckBenchmark(
        name="Jamming 6: <<user>> Pmax=? [ F sent>=slots/2 ] (Small)",
        model_path="tests/csg/jamming6.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=1,
        constants={"slots": 10},
    ),
    CsgCheckBenchmark(
        name="Jamming 6: <<user>> Pmax=? [ F sent>=slots/2 ] (Medium)",
        model_path="tests/csg/jamming6.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=1,
        constants={"slots": 23},
    ),
    CsgCheckBenchmark(
        name='Jamming 6:<<user>> R{"rew"}max=? [ F t=slots+1 ] (Small)',
        model_path="tests/csg/jamming6.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=2,
        constants={"slots": 10},
    ),
    CsgCheckBenchmark(
        name='Jamming 6:<<user>> R{"rew"}max=? [ F t=slots+1 ] (Medium)',
        model_path="tests/csg/jamming6.prism",
        prop_path="tests/csg/jamming.prop",
        prop_index=2,
        constants={"slots": 23},
    ),
    CsgCheckBenchmark(
        name="Aloha Backoff 3: <<usr1>>Pmax=?[F (s1=3 & t<=D)] (Small)",
        model_path="tests/csg/aloha_backoff3.prism",
        prop_path="tests/csg/aloha_backoff3.prop",
        prop_index=3,
        constants={"bcmax": 4, "D": 4, "q": 0.8},
    ),
    CsgCheckBenchmark(
        name="Aloha Backoff 3: <<usr1>>Pmax=?[F (s1=3 & t<=D)] (Medium)",
        model_path="tests/csg/aloha_backoff3.prism",
        prop_path="tests/csg/aloha_backoff3.prop",
        prop_index=3,
        constants={"bcmax": 4, "D": 5, "q": 0.8},
    ),
    CsgCheckBenchmark(
        name='Aloha Backoff 3: <<usr1>>R{"time"}min=?[F s1=3] (Small)',
        model_path="tests/csg/aloha_backoff3.prism",
        prop_path="tests/csg/aloha_backoff3.prop",
        prop_index=1,
        constants={"bcmax": 2, "D": 2, "q": 0.8},
    ),
    CsgCheckBenchmark(
        name='Aloha Backoff 3: <<usr1>>R{"time"}min=?[F s1=3] (Medium)',
        model_path="tests/csg/aloha_backoff3.prism",
        prop_path="tests/csg/aloha_backoff3.prop",
        prop_index=1,
        constants={"bcmax": 3, "D": 3, "q": 0.8},
    ),
    CsgCheckBenchmark(
        name='Robot Coordination: <<robot1>>Pmax=? [ !"crash" U "goal1" ] (Medium)',
        model_path="tests/csg/robot_coordination2.prism",
        prop_path="tests/csg/robot_coordination2.prop",
        prop_index=1,
        constants={"q": 0.1, "l": 10},
        extra_prismulti_constants={"k": 1},
    ),
    CsgCheckBenchmark(
        name='Robot Coordination: <<robot1>>Pmax=? [ !"crash" U "goal1" ] (Large)',
        model_path="tests/csg/robot_coordination2.prism",
        prop_path="tests/csg/robot_coordination2.prop",
        prop_index=1,
        constants={"q": 0.1, "l": 13},
        extra_prismulti_constants={"k": 1},
    ),
    CsgCheckBenchmark(
        name='Robot Coordination: <<robot1>>R{"time1"}min=? [ F "goal1" ] (Small)',
        model_path="tests/csg/robot_coordination2.prism",
        prop_path="tests/csg/robot_coordination2.prop",
        prop_index=3,
        constants={"q": 0.1, "l": 8},
        extra_prismulti_constants={"k": 1},
    ),
    CsgCheckBenchmark(
        name='Robot Coordination: <<robot1>>R{"time1"}min=? [ F "goal1" ] (Medium)',
        model_path="tests/csg/robot_coordination2.prism",
        prop_path="tests/csg/robot_coordination2.prop",
        prop_index=3,
        constants={"q": 0.1, "l": 10},
        extra_prismulti_constants={"k": 1},
    ),
    CsgCheckBenchmark(
        name='IDS Simple: <<policy>> R{"damage"}min=? [F r=rounds ] (Small)',
        model_path="tests/csg/ids_simple.prism",
        prop_path="tests/csg/ids.prop",
        prop_index=1,
        constants={"rounds": 250, "K": 250},
    ),
    CsgCheckBenchmark(
        name='IDS Simple: <<policy>> R{"damage"}min=? [F r=rounds ] (Medium)',
        model_path="tests/csg/ids_simple.prism",
        prop_path="tests/csg/ids.prop",
        prop_index=1,
        constants={"rounds": 500, "K": 500},
    ),
    CsgCheckBenchmark(
        name='IDS Simple: <<policy>> R{"i_damage"}min=? [ F r=K ] (Small)',
        model_path="tests/csg/ids_simple.prism",
        prop_path="tests/csg/ids.prop",
        prop_index=2,
        constants={"rounds": 250, "K": 250},
    ),
    CsgCheckBenchmark(
        name='IDS Simple: <<policy>> R{"i_damage"}min=? [ F r=K ] (Medium)',
        model_path="tests/csg/ids_simple.prism",
        prop_path="tests/csg/ids.prop",
        prop_index=2,
        constants={"rounds": 500, "K": 500},
    ),
    CsgCheckBenchmark(
        name='IDS Simple: <<policy>> R{"i_damage"}min=? [ F r=K ] (Large)',
        model_path="tests/csg/ids_simple.prism",
        prop_path="tests/csg/ids.prop",
        prop_index=2,
        constants={"rounds": 750, "K": 750},
    ),
)


# 17 symbolic-compatible construction benchmarks from Thesis Table 6.2 /
# bench_def_model_construction.py (excludes User Centric, which OOMs symbolically).
CSG_CONSTRUCTION_BENCHMARKS: tuple[CsgConstructionBenchmark, ...] = (
    # Jamming 4
    CsgConstructionBenchmark(
        name="Jamming 4 (Small)",
        model_path="tests/csg/jamming4.prism",
        constants={"slots": 25},
    ),
    CsgConstructionBenchmark(
        name="Jamming 4 (Medium)",
        model_path="tests/csg/jamming4.prism",
        constants={"slots": 50},
    ),
    CsgConstructionBenchmark(
        name="Jamming 4 (Large)",
        model_path="tests/csg/jamming4.prism",
        constants={"slots": 75},
    ),
    # Aloha Backoff 3
    CsgConstructionBenchmark(
        name="Aloha Backoff 3 (Small)",
        model_path="tests/csg/aloha_backoff3.prism",
        constants={"bcmax": 3, "D": 5, "q": 0.8},
    ),
    CsgConstructionBenchmark(
        name="Aloha Backoff 3 (Medium)",
        model_path="tests/csg/aloha_backoff3.prism",
        constants={"bcmax": 4, "D": 5, "q": 0.8},
    ),
    CsgConstructionBenchmark(
        name="Aloha Backoff 3 (Large)",
        model_path="tests/csg/aloha_backoff3.prism",
        constants={"bcmax": 6, "D": 5, "q": 0.8},
    ),
    # Power Control 2
    CsgConstructionBenchmark(
        name="Power Control 2 (Small)",
        model_path="tests/csg/power_control2.prism",
        constants={"powmax": 50, "emax": 50, "fail": 0.1},
    ),
    CsgConstructionBenchmark(
        name="Power Control 2 (Medium)",
        model_path="tests/csg/power_control2.prism",
        constants={"powmax": 75, "emax": 75, "fail": 0.1},
    ),
    CsgConstructionBenchmark(
        name="Power Control 2 (Large)",
        model_path="tests/csg/power_control2.prism",
        constants={"powmax": 100, "emax": 100, "fail": 0.1},
    ),
    # IDS Simple
    CsgConstructionBenchmark(
        name="IDS Simple (Small)",
        model_path="tests/csg/ids_simple.prism",
        constants={"rounds": 10000, "K": 10000},
    ),
    CsgConstructionBenchmark(
        name="IDS Simple (Medium)",
        model_path="tests/csg/ids_simple.prism",
        constants={"rounds": 20000, "K": 20000},
    ),
    CsgConstructionBenchmark(
        name="IDS Simple (Large)",
        model_path="tests/csg/ids_simple.prism",
        constants={"rounds": 40000, "K": 40000},
    ),
    # Robot Coordination 2
    CsgConstructionBenchmark(
        name="Robot Coordination 2 (Small)",
        model_path="tests/csg/robot_coordination2.prism",
        constants={"q": 0.1, "l": 10},
    ),
    CsgConstructionBenchmark(
        name="Robot Coordination 2 (Medium)",
        model_path="tests/csg/robot_coordination2.prism",
        constants={"q": 0.1, "l": 20},
    ),
    # Public Good
    CsgConstructionBenchmark(
        name="Public Good (Small)",
        model_path="tests/csg/public_good_game2.prism",
        constants={"kmax": 5, "emax": 5, "einit": 5, "f": 1},
    ),
    CsgConstructionBenchmark(
        name="Public Good (Medium)",
        model_path="tests/csg/public_good_game2.prism",
        constants={"kmax": 10, "emax": 10, "einit": 10, "f": 1},
    ),
    CsgConstructionBenchmark(
        name="Public Good (Large)",
        model_path="tests/csg/public_good_game2.prism",
        constants={"kmax": 20, "emax": 20, "einit": 20, "f": 1},
    ),
)

# Canonical construction group names passed to PRISM's `-b` filter so PRISM skips User Centric too.
PRISM_CONSTRUCTION_GROUPS: tuple[str, ...] = (
    "Jamming 4",
    "Aloha Backoff 3",
    "Power Control 2",
    "IDS Simple",
    "Robot Coordination 2",
    "Public Good",
)
