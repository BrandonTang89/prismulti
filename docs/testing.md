# Testing and Correctness Checks

`prismulti` combines regression tests against analytical/PRISM reference values, runtime mathematical invariant checks inside the symbolic checkers, metamorphic `(MT)BDD` `restrict` equivalence tests, and Sylvan concurrency/GC stress testing.

---

## Quick Commands

```bash
# Run all unit, integration, and doc tests (Bellman/partition checks enabled via debug_assertions)
cargo test -- --nocapture

# Targeted integration suites
cargo test --test parser_tests -- --nocapture
cargo test --test mdp_parser_tests -- --nocapture
cargo test --test mdp_analyze_tests -- --nocapture
cargo test --test csg_parser_tests -- --nocapture
cargo test --test csg_analyze_tests -- --nocapture
cargo test --test dtmc_sym_constr_tests -- --nocapture
cargo test --test mdp_sym_constr_tests -- --nocapture
cargo test --test csg_sym_constr_tests -- --nocapture
cargo test --test dtmc_sym_check_tests -- --nocapture
cargo test --test mdp_sym_check_tests -- --nocapture
cargo test --test csg_sym_check_tests -- --nocapture
cargo test --test sym_check_invariants -- --nocapture

# Formatting and lint checks (enforced by `nix flake check`)
cargo fmt -- --check
cargo clippy --all-targets -- --deny warnings
```

---

## Test Suite Overview

| Target / Script | Kind | What It Covers |
|---|---|---|
| `src/dd_manager.rs` (`#[cfg(test)]`) | Unit | Sylvan `BddNode`/`AddNode` primitives: `add_mask`, `add_restrict`, `add_max_abstract`/`add_min_abstract`, `add_leaf_stats`, `add_mod`, `+inf` sup-norm and `MVMult`, `bdd_exists_abstract`, `build_swap_map`, `var_set_from_indices`, `extract_leftmost_path`, bit encoding. |
| `src/sym_check/dtmc.rs` (`#[cfg(test)]`) | Unit | Exact BDD equality (`==`) of `prob0` and `prob1` with `use_restrict: true` vs. `false`. |
| `src/sym_check/mdp.rs` (`#[cfg(test)]`) | Unit | Exact BDD equality (`==`) of `prob0_a`, `prob0_e`, `prob1_a`, and `prob1_e` with `use_restrict: true` vs. `false`. |
| `src/sym_check/minimax.rs` (`#[cfg(test)]`) | Unit | Analytical fast paths (`1 x n`, `m x 1`, pure saddle points, shifted `2 x 2`), exact `+inf` column elimination, signed/negative payoffs, and `[0, 1]`-normalized `microlp` primal/dual minimax solving across symmetric, rectangular, and extreme-scale games. |
| `src/sym_check/csg.rs` (`#[cfg(test)]`) | Unit | Exact BDD equality (`==`) of `prob0_csg` and `prob1_csg` with `use_restrict: true` vs. `false`, plus hoisted/`R_Y`-projected `prob1_csg` against textbook `Apre_C`. |
| [`tests/parser_tests.rs`](../tests/parser_tests.rs) | Integration | DTMC model/property parsing, interspersed `const` declarations, optional initializers, strict bounds (`<k`), explicit `R`, renamed-module expansion, official PRISM Tier 1 & Tier 2 DTMC files. |
| [`tests/mdp_parser_tests.rs`](../tests/mdp_parser_tests.rs) | Integration | MDP model/property parsing (`Pmin=?`, `Pmax=?`, labels, bounds, Tier 1 & Tier 2 PRISM MDP files). |
| [`tests/mdp_analyze_tests.rs`](../tests/mdp_analyze_tests.rs) | Integration | Semantic analysis, unlabeled vs. explicit actions, local nondeterminism, renamed-module variable and simultaneous action renaming, validation errors. |
| [`tests/csg_parser_tests.rs`](../tests/csg_parser_tests.rs) | Integration | CSG model, `rewards ... endrewards` block, and rPATL property parsing (`csg`, `player ... endplayer`, multi-action lists, primed RHS expressions, `formula`, `min`/`max`/`pow`/`floor`/`mod`, untyped `const`, `<<C>> Pmax/min=?`, `<<C>> R{"name"\|idx}max/min=? [I=k \| C<=k \| F phi \| C]`, `<<1,2>>`, `<<>>`, `<<*>>`, mixed nonzero-sum `.prop` files). |
| [`tests/csg_analyze_tests.rs`](../tests/csg_analyze_tests.rs) | Integration | CSG semantic validation: player/module ownership, disjoint per-player actions, multi-module players, reward structure validation/resolution (`Default`/`Name`/`Index`), formula/constant expansion in rewards, rejection of invalid reward items/bounds, coalition resolution. |
| [`tests/dtmc_sym_constr_tests.rs`](../tests/dtmc_sym_constr_tests.rs) | Integration | Symbolic DTMC construction: transition ADD node/terminal/minterm counts, reachable states, dead-end self-loops, concurrent action uniform normalization, stochasticity invariants. |
| [`tests/mdp_sym_constr_tests.rs`](../tests/mdp_sym_constr_tests.rs) | Integration | Symbolic 3D MDP construction: `T(s, a, s')`, `T_01`, valid choices `M(s, a)`, Cartesian-product synchronization, canonical dead-end self-loops (`nd_zero`), zero-ND-bit degenerate models, Tier 1 & Tier 2 benchmarks. |
| [`tests/csg_sym_constr_tests.rs`](../tests/csg_sym_constr_tests.rs) | Integration | Symbolic CSG construction: state-above-action variable ordering, reachable states, deadlock freedom via idle actions, rectangularity of `Avail`, stochasticity, and reward ADD masking/bounds across unit models and PRISM-games benchmarks (`csg_rock_paper_scissors`, `jamming4`, `robot_coordination2`, `aloha_backoff3`, `ids_simple`, `power_control2`, `public_good_game2`). |
| [`tests/dtmc_sym_check_tests.rs`](../tests/dtmc_sym_check_tests.rs) | Integration | DTMC model checking regressions (`X`, `U<=k`, `U`, `R<=k`, `R`, `F`, `G`, reward-unsupported handling, Tier 1 & Tier 2 PRISM benchmarks). Automatically runs runtime Bellman/partition invariants in debug builds. |
| [`tests/mdp_sym_check_tests.rs`](../tests/mdp_sym_check_tests.rs) | Integration | MDP model checking regressions (`Pmin=?`/`Pmax=?`, end components, deadlocks, Tier 1 & Tier 2 PRISM benchmarks including `consensus_coin2`, `firewire_abst`, `leader_async3`, `phil_nofair3`). Automatically runs runtime Bellman/partition invariants in debug builds. |
| [`tests/csg_sym_check_tests.rs`](../tests/csg_sym_check_tests.rs) | Integration | CSG hybrid model checking regressions for both probabilities (`X`, `U<=k`, `U`, `F`, `G`, `R`, empty/total coalitions) and expected rewards (`I=k`, `C<=k`, `F phi`, `+inf` column pruning, zero-reward cycle Phase-1 `R_gamma`, signed negative rewards, `csg_rock_paper_scissors`, `rps2`, `rps2_rounds`, `aloha_backoff2`, `aloha_backoff3`, `jamming4`, `ids_simple`, `robot_coordination2`, `[C]` and nonzero-sum `Unsupported`). Automatically runs runtime minimax Bellman/partition invariants in debug builds. |
| [`tests/sym_check_invariants.rs`](../tests/sym_check_invariants.rs) | Integration | Metamorphic & structural invariants across all reachable states: full-ADD `restrict` on-vs-off equivalence (DTMC/MDP/CSG probabilities & rewards), `parallel_lp` on-vs-off equivalence (CSG), probability bounds $[0, 1]$, $P_{\min} \le P_{\max}$, and CSG zero-sum coalition duality & monotonicity for probabilities and rewards. |
| [`tests/stress_concurrency.py`](../tests/stress_concurrency.py) | Stress script | Runs compiled DD test binaries concurrently across profiles, Lace worker counts, low-memory GC caps, and cache contention ratios to surface race conditions or missing GC root protection. |

---

## Configuring Symbolic Checking (`CheckConfig`)

Symbolic model checking behavior is configured via [`CheckConfig`](../src/sym_check/mod.rs):

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckConfig {
    /// Apply Coudert-Madre `(MT)BDD` `restrict` optimizations inside hot loops.
    pub use_restrict: bool,
    /// Verify post-solve Bellman residuals and state-partition invariants.
    pub check_invariants: bool,
    /// Solve distinct matrix-game sub-ADD roots in parallel on Lace workers in CSG `hybridVal`.
    pub parallel_lp: bool,
    /// Sup-norm convergence tolerance for iterative solvers (default `1e-10`).
    pub epsilon: f64,
}
```

Default values (`CheckConfig::default()`):
- `use_restrict`: `true`
- `check_invariants`: `cfg!(debug_assertions)` (`true` in debug builds and `cargo test`, `false` in `--release`)
- `parallel_lp`: `true`
- `epsilon`: `1e-10` (`dd::epsilon()`)

### Rust APIs

- Default-config entry points (used by standard regression tests):
  - `sym_check::evaluate_property_at_initial_state(dtmc, property)`
  - `sym_check::evaluate_mdp_property_at_initial_state(mdp, property)`
  - `sym_check::evaluate_csg_property_at_initial_state(csg, property)`
- Explicit-config entry points:
  - `sym_check::evaluate_property_at_initial_state_with_config(dtmc, property, config)`
  - `sym_check::evaluate_mdp_property_at_initial_state_with_config(mdp, property, config)`
  - `sym_check::evaluate_csg_property_at_initial_state_with_config(csg, property, config)`
- Full probability-ADD entry points (return `Result<Option<AddNode>>`, allowing tests to inspect every reachable state rather than only the initial state):
  - `sym_check::evaluate_property_add_with_config(dtmc, property, config)`
  - `sym_check::evaluate_mdp_property_add_with_config(mdp, property, config)`
  - `sym_check::evaluate_csg_property_add_with_config(csg, property, config)`
  - Callers must root the returned `AddNode` across subsequent Sylvan calls (for example, via `protected_add!`).

### CLI Flags

In [`src/main.rs`](../src/main.rs), `CheckConfig` can be controlled directly from the CLI:
- `--no-restrict`: sets `use_restrict = false` (useful for debugging or benchmarking the speedup of `restrict` without recompiling).
- `--verify`: sets `check_invariants = true` even in `--release` builds (in debug builds `check_invariants` is already enabled by default).
- `--no-parallel-lp`: sets `parallel_lp = false` for sequential CSG `hybridVal` LP solving.
- `--epsilon <f64>`: overrides the iterative convergence tolerance (defaults to `1e-10`; pass `--epsilon 1e-6` to match PRISM's default `termCritParam`).

Example:
```bash
cargo run --release -- \
  --model-type mdp \
  --model tests/mdp/consensus_coin2.prism \
  --prop-file tests/mdp/consensus_coin.prop \
  --const K=2,k=30 \
  --verify
```

---

## Runtime Bellman Residual and Partition Invariants

When `config.check_invariants` is `true`, DTMC (`src/sym_check/dtmc.rs`), MDP (`src/sym_check/mdp.rs`), and CSG (`src/sym_check/csg.rs`) unbounded solvers call their post-solve verification helpers (`verify_unbounded_until_solution`, `verify_csg_unbounded_until_solution`, `verify_csg_reach_reward_solution`) before returning. They check three invariants:

1. **State-space partition:**
   - Probabilities: $S_{\text{no}}, S_{\text{yes}}, S_?$ pairwise disjoint with $S_{\text{no}} \cup S_{\text{yes}} \cup S_? = S_{\text{reachable}}$.
   - CSG reachability rewards: $S_{\text{target}}, S_\infty, S_?$ pairwise disjoint with $S_{\text{target}} \cup S_\infty \cup S_? = S_{\text{reachable}}$.
2. **Boundary values:**
   - Probabilities: `0.0` on $S_{\text{no}}$ and `1.0` on $S_{\text{yes}}$ (within $10 \cdot \varepsilon$).
   - CSG reachability rewards: `0.0` on $S_{\text{target}}$ and unreachable states, and $+\infty$ on $S_\infty$.
3. **Unrestricted one-step Bellman / linear-system residual on $S_?$:**
   - Re-evaluates one step using the **original, unrestricted** `transitions()` (and reward) ADDs (not the restricted `t_question` or Jacobi `a_prime`):
     - **DTMC:** $\max_{s \in S_?} \left|\,\hat{x}(s) - \sum_{s'} P(s, s')\,\hat{x}(s')\,\right| \le 10 \cdot \varepsilon$
     - **MDP:** $\max_{s \in S_?} \left|\,\hat{x}(s) - \operatorname*{opt}_{a \in A(s)} \sum_{s'} P(s, a, s')\,\hat{x}(s')\,\right| \le 10 \cdot \varepsilon$
     - **CSG (prob / reward):** $\max_{s \in S_?} \left|\,\hat{x}(s) - \bigl(R_{\text{state}}(s) + \operatorname{Val}(R_{\text{trans}} + T \cdot \hat{x})(s)\bigr)\,\right| \le 10 \cdot \text{vi\_tol}$
   - **Why the tolerance is safe:** Both Jacobi on $S_?$ and MDP value iteration apply a non-expansive operator in $\|\cdot\|_\infty$. Whenever the solver terminates with $\|x_{k+1} - x_k\|_\infty \le \varepsilon$, the exact one-step residual satisfies $\|T(x_{k+1}) - x_{k+1}\|_\infty \le \|x_{k+1} - x_k\|_\infty \le \varepsilon$. Multiplying by `10.0` (`1e-9` for $\varepsilon = 10^{-10}$) absorbs floating-point rounding without causing false positives.
   - **Cost:** Only one extra symbolic matrix-vector multiply after convergence, so enabling it by default under `cfg!(debug_assertions)` adds negligible overhead to `cargo test`.

### Scope and Limitations

Checking the one-step Bellman residual verifies that the returned vector satisfies the Bellman equation against the unrestricted transition matrix (catching bugs in `restrict`, masking, `resolve_nd_choice`, or solver plumbing). However, because standard Jacobi/Value Iteration stops on consecutive iterates $\|x_{k+1} - x_k\|_\infty \le \varepsilon$, a small one-step residual alone does **not** guarantee a bound on distance to the true fixpoint $\|x_k - x^*\|_\infty$ for slow-mixing models (see `mdp_ii_accuracy.prism`), nor does it independently prove precomputation soundness if an end component were mishandled.

---

## `restrict` On-vs-Off Equivalence Tests

Coudert–Madre `(MT)BDD` `restrict` replaces values outside a care set with arbitrary don't-care values to shrink diagram sizes (see [dd_restrict.md](dd_restrict.md)). Because disabling `restrict` can make large models significantly slower, we do **not** run both modes automatically under `debug_assertions`. Instead, `restrict` equivalence is checked explicitly at two levels:

1. **Precomputation unit tests (`src/sym_check/dtmc.rs`, `src/sym_check/mdp.rs`):**
   - Run `prob0`/`prob1` and `prob0_a`/`prob0_e`/`prob1_a`/`prob1_e` with `use_restrict: true` and `use_restrict: false` and assert **exact BDD node equality (`==`)**.
2. **Full-ADD integration tests ([`tests/sym_check_invariants.rs`](../tests/sym_check_invariants.rs)):**
   - Evaluate every property on representative DTMC models (`knuth_die`, `pctl_until`, `bounded_reach_1`, `bounded_reach_2`, `simple2_dtmc`, `brp`) and MDP models (`simple_mdp`, `pctl_until`, `robot`, `safety_fig9`, `mdp_lp_precomp`, `mdp_ii_accuracy`, `consensus_coin2`) with both `use_restrict: true` and `use_restrict: false` (and `check_invariants: true`).
   - Mask both returned ADDs to `reachable` and assert `dd::add_equal_sup_norm(..., 10.0 * dd::epsilon())` over **every reachable state**.
   - Also verify all reachable probabilities lie in $[0, 1]$ (within `dd::epsilon()`) and that $P_{\min}(s) \le P_{\max}(s)$ holds at every reachable state (`mdp_pmin_le_pmax_on_all_reachable_states`).

When adding new models to `tests/sym_check_invariants.rs`, choose small constant parameters (e.g., `K=1, k=5` for `consensus_coin2`) so the `use_restrict: false` runs stay fast.

---

## Concurrency and Sylvan GC Stress Testing

Because Sylvan uses pointer-based GC root protection (`protected_bdd!`/`protected_add!`, see [dd_usage.md](dd_usage.md)), missing GC roots often only manifest under memory pressure or multi-threaded execution. Use [`tests/stress_concurrency.py`](../tests/stress_concurrency.py) to stress the DD test suites:

```bash
# Default run (debug + release, default + GC-stress + cache-contention, workers 0,1,4)
python3 tests/stress_concurrency.py

# Include sym_check_invariants in a targeted GC-stress run
python3 tests/stress_concurrency.py \
  --profiles debug \
  --mode gc \
  --suites prismulti,dtmc_sym_check_tests,mdp_sym_check_tests,sym_check_invariants \
  --repeats 3
```

Key options:
- `--profiles debug,release`: Cargo profiles to build and execute.
- `--suites ...`: comma-separated test targets.
- `--workers 0,1,4`: `PRISM_SYLVAN_WORKERS` values to sweep.
- `--mode all|both|default|gc|cache`: selects default, low-memory GC (`--gc-memory-cap`, `--gc-initial-ratio`), and cache-contention (`--cache-table-ratio`) scenarios.
- `--repeats N` / `--concurrency M` / `--test-threads T`: repetition and parallelism controls.

---

## CSG Thesis Benchmarking (`prismulti` vs. Java PRISM-games)

To compare `prismulti` against Java PRISM-games (`PrismSymbolicConcurrentStochasticGames`) on Brandon Tang's thesis benchmarks (19 LP-based model-checking cases from Table 6.4 and 17 symbolic-compatible model-construction cases from Table 6.2), run the two engines **separately** so they never interfere with each other, then generate a side-by-side comparison report:

```bash
# 1. Run Rust (`prismulti`) benchmarks (Rust-MT + Rust-1T, 3 runs each, --epsilon 1e-6)
python3 benches/bench_csg.py \
  --suite all \
  --engine prismulti \
  --runs 3 \
  --epsilon 1e-6 \
  --out-dir target/csg_benchmarks

# 2. Run Java PRISM benchmarks separately using PRISM's unmodified scripts (MTBDD + Exp w Cache)
cd /path/to/PrismSymbolicConcurrentStochasticGames
nix develop -c python3 -m csgBenchmarks.bench_csg_model_check \
  -v -r 3 -m MTBDD "Exp w Cache" \
  --csv /path/to/prismulti/target/csg_benchmarks/prism_check.csv

nix develop -c python3 -m csgBenchmarks.bench_csg_model_construction \
  -v -r 3 --mtbdd-only \
  -b "Jamming 4" "Aloha Backoff 3" "Power Control 2" "IDS Simple" "Robot Coordination 2" "Public Good" \
  --csv /path/to/prismulti/target/csg_benchmarks/prism_construction.csv

# 3. Cross-check results and generate Markdown tables (speedups, phase timings, peak RSS)
cd /path/to/prismulti
python3 benches/compare_csg_results.py --dir target/csg_benchmarks
```

`benches/bench_csg.py` also supports `--engine prism --prism-repo <path>` (delegating directly to the PRISM commands above) and `--engine both` (running all `prismulti` cases first, pausing for `--cooldown`, then running PRISM sequentially). Use `--filter "Jamming 4" --runs 2` for a quick smoke check.
