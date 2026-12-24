# AGENTS

## Fast Start
- Always run `cargo fmt` after editing Rust code (and verify with `cargo fmt -- --check`), as `nix flake check` enforces formatting via `prismulti-fmt` (along with `prismulti-clippy` using `cargo clippy --all-targets -- --deny warnings` and `prismulti-tests`).
- Run all tests with `cargo test -- --nocapture`.
- All tests run well under 10 seconds, so use that as a timeout, some changes may cause timeouts if they cause deadlocks/livelocks, etc.
- Run one integration test file with `cargo test --test dtmc_sym_constr_tests -- --nocapture` (or `mdp_sym_constr_tests`).
- Run symbolic checking tests with `cargo test --test dtmc_sym_check_tests -- --nocapture`, `cargo test --test mdp_sym_check_tests -- --nocapture`, or `cargo test --test sym_check_invariants -- --nocapture`.
- Run parser/analysis integration tests with `cargo test --test parser_tests -- --nocapture`, `cargo test --test mdp_parser_tests -- --nocapture`, and `cargo test --test mdp_analyze_tests -- --nocapture`.
- Run one test case with `cargo test --test dtmc_sym_constr_tests dtmc_simple_constr -- --nocapture`.
- Run the CLI on a DTMC with constants: `cargo run -- --model tests/dtmc/brp.prism --model-type dtmc --const N=1,MAX=2`.
- Run the CLI on a DTMC with a property file: `cargo run -- --model tests/dtmc/knuth_die.prism --model-type dtmc --prop-file tests/dtmc/knuth_die.prop --props 2,3 --const x=4`.
- Run the CLI on an MDP with properties and constants: `cargo run -- --model tests/mdp/consensus_coin2.prism --model-type mdp --prop-file tests/mdp/consensus_coin.prop --const K=2,k=30`.

## Build / Tooling Facts
- Parser generation is automatic via `build.rs` (`lalrpop::process_root()`), so grammar edits in `src/parser/parser.lalrpop` are picked up by normal Cargo builds.
- Release profile keeps debug symbols (`[profile.release] debug = true`, `strip = "none"`) for profiling.
- Default feature `build-sylvan` is enabled and wires to `sylvan-sys-prismulti/build_sylvan` in `Cargo.toml`.
- `crates/sylvan-sys-prismulti` builds and links static `lace` (`v1.11.1`), `sylvan` (`v1.12.8`), and `wrapper` libraries via CMake/FetchContent when `build-sylvan` is enabled.
- Runtime tuning is env-driven in `DDManager`: `PRISM_SYLVAN_WORKERS` (default `0`), `PRISM_SYLVAN_MEMORY_CAP` (default `1<<30`), `PRISM_SYLVAN_TABLE_RATIO`, `PRISM_SYLVAN_INITIAL_RATIO`, and `PRISM_SYLVAN_GRANULARITY`.
- Toolchain is pinned via `rust-toolchain.toml`.

## Architecture (what matters when editing)
- DTMC flow: `src/main.rs` -> `parser::parse_dtmc` (+ optional `parser::parse_dtmc_props`) -> `analyze::analyse_dtmc` -> `constr_symbolic::build_symbolic_dtmc` -> `reachability::compute_reachable_and_filter` -> `sym_check::evaluate_property_at_initial_state` (or `*_with_config` using `CheckConfig`).
- MDP flow: `src/main.rs` -> `parser::parse_mdp` (+ optional `parser::parse_mdp_props`) -> `analyze::analyse_mdp` -> `constr_symbolic::build_symbolic_mdp` -> `reachability::compute_reachable_and_filter_mdp` -> `sym_check::evaluate_mdp_property_at_initial_state` (or `*_with_config` using `CheckConfig`).
- Sylvan API usage should stay inside `src/dd_manager.rs` (runtime init/config) and `src/dd_manager/dd.rs` (BDD/ADD operations).
- `SymbolicStateSpace` (`src/symbolic_state_space.rs`) owns the shared DD manager, interleaved `(curr, next)` state encoding, and lazily cached state-space BDDs (`init`, `reachable`, `curr_next_identity`) via `OnceCell`; both `SymbolicDTMC` (`src/symbolic_dtmc.rs`) and `SymbolicMDP` (`src/symbolic_mdp.rs`) embed it via `Deref`/`DerefMut`.
- `SymbolicMDP` additionally allocates top-level nondeterministic choice variables (`A_sel`, `A_local`) above `(curr, next)` and caches 0-1 support `T_01(s, a, s')` and valid state-choice pairs `M(s, a)`.
- Reachability filtering and dead-end self-loop completion are centralized in `SymbolicDTMC::set_reachable_and_filter` and `SymbolicMDP::set_reachable_and_filter` (which binds dead-end self-loops to canonical `nd_zero(a)`).

## Sylvan Type Discipline (critical)
- `BddNode` wraps nodes used with `Sylvan_*` boolean operations.
- `AddNode` wraps nodes used with `Sylvan_mtbdd_*` numeric operations.
- Convert explicitly when crossing APIs:
  - ADD -> BDD: `add_to_bdd` / `add_to_bdd_pattern`
  - BDD -> ADD: `bdd_to_add`
- `add_ite` accepts a `BddNode` condition and uses Sylvan MTBDD ITE (`Sylvan_mtbdd_ite`) directly.
- Abstraction helpers are explicitly separated by intent: `add_sum_abstract`, `add_or_abstract`, `add_max_abstract`, and `add_min_abstract`.
- Numerical convergence checks use `add_equal_sup_norm(..., dd::epsilon())` (`EPS = 1e-10`).

## Test Expectations You Should Not Accidentally Break
- `tests/dtmc_sym_constr_tests.rs` and `tests/mdp_sym_constr_tests.rs` assert transition ADD node/terminal/minterm counts, reachable states, valid choices, and stochasticity invariants for regression models.
- `tests/parser_tests.rs`, `tests/mdp_parser_tests.rs`, and `tests/mdp_analyze_tests.rs` cover interspersed `const` declarations, optional constant initializers, renamed-module expansion (including action renaming), unlabeled commands, and property-file parsing.
- `tests/dtmc_sym_check_tests.rs` and `tests/mdp_sym_check_tests.rs` include regressions for `Next`, bounded/unbounded `Until`/`Release`/`F`/`G`, end components, and official PRISM Tier 1 & Tier 2 DTMC/MDP benchmarks; in debug builds, `CheckConfig::default()` automatically enforces post-solve partition, boundary, and unrestricted Bellman residual invariants.
- `tests/sym_check_invariants.rs` (plus unit tests in `src/sym_check/dtmc.rs` and `src/sym_check/mdp.rs`) verifies `use_restrict: true` vs. `false` equivalence on precomputation BDDs and full reachable-state probability ADDs, `[0, 1]` bounds, and `Pmin <= Pmax` across all reachable states (see `docs/testing.md`).

<!-- code-review-graph MCP tools -->
## MCP Tools: code-review-graph

**IMPORTANT: If code-review-graph MCP tools are available in your client,
use them before broad Grep/Glob/Read scans.** They are usually faster,
cheaper (fewer tokens), and provide structural context (callers,
dependents, test coverage).

### When to use graph tools FIRST

- **Exploring code**: `semantic_search_nodes` or `query_graph` instead of Grep
- **Understanding impact**: `get_impact_radius` instead of manually tracing imports
- **Code review**: `detect_changes` + `get_review_context` instead of reading entire files
- **Finding relationships**: `query_graph` with callers_of/callees_of/imports_of/tests_for
- **Architecture questions**: `get_architecture_overview` + `list_communities`

Fall back to Grep/Glob/Read when graph tools are unavailable or don't cover what you need.

### Key Tools

| Tool | Use when |
|------|----------|
| `detect_changes` | Reviewing code changes — gives risk-scored analysis |
| `get_review_context` | Need source snippets for review — token-efficient |
| `get_impact_radius` | Understanding blast radius of a change |
| `get_affected_flows` | Finding which execution paths are impacted |
| `query_graph` | Tracing callers, callees, imports, tests, dependencies |
| `semantic_search_nodes` | Finding functions/classes by name or keyword |
| `get_architecture_overview` | Understanding high-level codebase structure |
| `refactor_tool` | Planning renames, finding dead code |

### Workflow

1. If the graph is available, start with `detect_changes` during review.
2. Use `get_affected_flows` to understand impact.
3. Use `query_graph` with pattern `tests_for` to check coverage.
4. Use Grep/Glob/Read for gaps or deeper file-level details.
