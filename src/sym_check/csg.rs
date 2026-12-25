//! Hybrid symbolic probabilistic model checking for Concurrent Stochastic Games (CSGs).
//!
//! Evaluates zero-sum two-coalition rPATL probability queries
//! (`<<C>> Pmax=? [psi]` and `<<C>> Pmin=? [psi]`) following Brandon Tang's thesis
//! (Chapters 5--6) and PRISM-games' hybrid MTBDD + LP approach:
//! - Next (`X phi`): symbolic matrix-vector multiply + hybrid minimax `val`
//! - Bounded Until (`phi1 U<=k phi2`): `k`-step minimax Bellman backup with `add_restrict`
//! - Unbounded Until (`phi1 U phi2`): BDD qualitative precomputations (`prob0_csg` and
//!   hoisted/`R_Y`-projected `prob1_csg`) + minimax value iteration on `S_?`
//! - Release & Globally (`R`, `R<=k`, `G`, `G<=k`): zero-sum coalition duality
//!
//! Inside `val_min_max_hybrid`, distinct matrix-game sub-ADD roots are extracted and solved
//! in parallel across Lace's existing work-stealing thread pool (`dd::lace_parallel_for`),
//! and the state ADD is reconstructed in parallel via `Sylvan_mtbdd_uapply`
//! (`dd::add_substitute_subtrees`).

use std::cell::UnsafeCell;
use std::collections::HashMap;

use anyhow::{Result, bail};
use tracing::{debug, info, trace};

use crate::ast::{CSGProperty, Coalition, Expr, PathFormula};
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::ProtectedVarSetSlot;
use crate::dd_manager::{AddNode, BDDVAR, BddNode, VarSet};
use crate::sym_check::minimax::{MatrixGame, MicroLpMinimaxSolver, MinimaxSolver};
use crate::sym_check::{
    CheckConfig, INVARIANT_TOLERANCE_MULTIPLIER, PropertyEvaluation, evaluate_add_in_initial_state,
    negate_expr, parse_non_negative_bound, state_formula_to_bdd,
};
use crate::symbolic_csg::SymbolicCSG;
use crate::{protected_add, protected_bdd};

/// Minimum number of distinct action-subtree roots before fanning out across Lace workers.
const PARALLEL_LP_THRESHOLD: usize = 4;

/// Query optimization direction for coalition `C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptDir {
    Min,
    Max,
}

impl OptDir {
    fn label(self) -> &'static str {
        match self {
            OptDir::Min => "Pmin",
            OptDir::Max => "Pmax",
        }
    }
}

/// Partition of CSG action DD variables between the maximizing and minimizing coalitions.
///
/// Zero-sum duality (`<<C>> Pmin=? [psi] == <<N\C>> Pmax=? [psi]`) is folded directly
/// into this split so all downstream operators work uniformly in max-min form.
struct CoalitionSplit {
    maxi_vars: Vec<BDDVAR>,
    mini_vars: Vec<BDDVAR>,
    maxi_var_set: ProtectedVarSetSlot,
    mini_var_set: ProtectedVarSetSlot,
    /// Bitmask over `csg.all_act_var_indices` (bit `n - 1 - pos` = var `pos`) for maximizer.
    maxi_mask: u128,
    /// Bitmask over `csg.all_act_var_indices` (bit `n - 1 - pos` = var `pos`) for minimizer.
    mini_mask: u128,
}

impl CoalitionSplit {
    /// Builds a max-min coalition partition for `<<coalition>> P_{dir}=?`.
    fn new(csg: &SymbolicCSG, coalition: &[usize], dir: OptDir) -> Self {
        let num_players = csg.info.num_players();
        let mut is_in_coalition = vec![false; num_players];
        for &p in coalition {
            assert!(
                p < num_players,
                "Coalition player index {p} out of bounds for {num_players} players"
            );
            is_in_coalition[p] = true;
        }

        let mut maxi_vars = Vec::new();
        let mut mini_vars = Vec::new();
        let mut maxi_mask = 0u128;
        let mut mini_mask = 0u128;

        let total_act_vars = csg.all_act_var_indices.len();
        assert!(
            total_act_vars <= 128,
            "CSG hybrid solver supports at most 128 action DD variables (got {total_act_vars})"
        );

        let mut bit_pos = 0usize;
        for (p, p_vars) in csg.player_act_var_indices.iter().enumerate() {
            let is_maxi = match dir {
                OptDir::Max => is_in_coalition[p],
                OptDir::Min => !is_in_coalition[p],
            };
            for &var in p_vars {
                let bit = 1u128 << (total_act_vars - 1 - bit_pos);
                if is_maxi {
                    maxi_vars.push(var);
                    maxi_mask |= bit;
                } else {
                    mini_vars.push(var);
                    mini_mask |= bit;
                }
                bit_pos += 1;
            }
        }
        debug_assert_eq!(bit_pos, total_act_vars);
        debug_assert_eq!(maxi_mask & mini_mask, 0);

        let maxi_var_set = ProtectedVarSetSlot::new(if maxi_vars.is_empty() {
            dd::var_set_empty()
        } else {
            dd::var_set_from_indices(&maxi_vars)
        });
        let mini_var_set = ProtectedVarSetSlot::new(if mini_vars.is_empty() {
            dd::var_set_empty()
        } else {
            dd::var_set_from_indices(&mini_vars)
        });

        Self {
            maxi_vars,
            mini_vars,
            maxi_var_set,
            mini_var_set,
            maxi_mask,
            mini_mask,
        }
    }

    /// Swaps maximizing and minimizing coalitions (used for Release / Globally duality).
    fn flipped(&self) -> Self {
        Self {
            maxi_vars: self.mini_vars.clone(),
            mini_vars: self.maxi_vars.clone(),
            maxi_var_set: ProtectedVarSetSlot::new(self.mini_var_set.get()),
            mini_var_set: ProtectedVarSetSlot::new(self.maxi_var_set.get()),
            maxi_mask: self.mini_mask,
            mini_mask: self.maxi_mask,
        }
    }

    #[inline]
    fn maxi_var_set(&self) -> VarSet {
        self.maxi_var_set.get()
    }

    #[inline]
    fn mini_var_set(&self) -> VarSet {
        self.mini_var_set.get()
    }
}

/// Disjoint per-index result slots enabling lock-free writes inside `dd::lace_parallel_for`.
struct SyncResultSlots {
    slots: Vec<UnsafeCell<Option<Result<f64>>>>,
}

// SAFETY: Every task index `i in 0..len` in `dd::lace_parallel_for` executes strictly once
// on a disjoint slot `slots[i]`, and `Lace_parallel_for` synchronizes all workers before return.
unsafe impl Sync for SyncResultSlots {}

impl SyncResultSlots {
    fn new(len: usize) -> Self {
        let mut slots = Vec::with_capacity(len);
        for _ in 0..len {
            slots.push(UnsafeCell::new(None));
        }
        Self { slots }
    }

    /// # Safety
    /// Caller must ensure `idx < len` and each `idx` is written at most once across all threads.
    #[inline]
    unsafe fn write(&self, idx: usize, val: Result<f64>) {
        unsafe {
            *self.slots[idx].get() = Some(val);
        }
    }

    fn into_results(self) -> Vec<Result<f64>> {
        self.slots
            .into_iter()
            .map(|cell| {
                cell.into_inner()
                    .expect("every parallel LP slot must be written exactly once")
            })
            .collect()
    }
}

/// Extracts the dense matrix game for a single action sub-ADD root and computes its minimax value.
///
/// Only performs read-only Sylvan node lookups and pure Rust LP solving, so it is safe to run
/// concurrently across Lace worker threads.
fn extract_and_solve_action_root(
    act_root: AddNode,
    all_act_vars: &[BDDVAR],
    sentinel: AddNode,
    maxi_mask: u128,
    mini_mask: u128,
    solver: &MicroLpMinimaxSolver,
) -> Result<f64> {
    let mut entries: Vec<(u128, f64)> = Vec::new();
    dd::add_extract_action_entries(act_root, all_act_vars, sentinel, &mut entries);
    if entries.is_empty() {
        return Ok(0.0);
    }

    let mut row_keys: Vec<u128> = Vec::with_capacity(entries.len());
    let mut col_keys: Vec<u128> = Vec::with_capacity(entries.len());
    for &(mask, _) in &entries {
        row_keys.push(mask & maxi_mask);
        col_keys.push(mask & mini_mask);
    }
    row_keys.sort_unstable();
    row_keys.dedup();
    col_keys.sort_unstable();
    col_keys.dedup();

    let nrows = row_keys.len();
    let ncols = col_keys.len();

    // Fast paths for degenerate 1 x n or m x 1 sub-games (zero matrix allocation).
    if nrows == 1 {
        let mut best = f64::INFINITY;
        for &(_, val) in &entries {
            if !val.is_finite() {
                bail!("Non-finite payoff {val} in CSG action sub-game");
            }
            if val < best {
                best = val;
            }
        }
        return Ok(best);
    }
    if ncols == 1 {
        let mut best = f64::NEG_INFINITY;
        for &(_, val) in &entries {
            if !val.is_finite() {
                bail!("Non-finite payoff {val} in CSG action sub-game");
            }
            if val > best {
                best = val;
            }
        }
        return Ok(best);
    }

    if entries.len() != nrows * ncols {
        bail!(
            "Non-rectangular CSG action sub-game: {} available entries for {}x{} row/col actions",
            entries.len(),
            nrows,
            ncols
        );
    }

    let mut payoffs = vec![f64::NAN; nrows * ncols];
    for &(mask, val) in &entries {
        let r = row_keys
            .binary_search(&(mask & maxi_mask))
            .expect("row key must exist");
        let c = col_keys
            .binary_search(&(mask & mini_mask))
            .expect("col key must exist");
        payoffs[r * ncols + c] = val;
    }

    let game = MatrixGame::new(nrows, ncols, payoffs);
    solver.solve(&game)
}

/// Evaluates the minimax Bellman operator `Val(Z, avail)` over `active_states`.
///
/// Dispatches to symbolic `max`/`min` abstraction when either coalition has no action
/// variables (`valTrivial`), and otherwise runs the hybrid Lace-parallel extraction,
/// `microlp` minimax solve, and `Sylvan_mtbdd_uapply` subtree substitution.
fn val_min_max_hybrid(
    csg: &SymbolicCSG,
    z: AddNode,
    avail: BddNode,
    active_states: BddNode,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    if active_states == dd::bdd_zero() || avail == dd::bdd_zero() {
        return Ok(dd::add_zero());
    }

    // Trivial case 0: no action variables at all.
    if split.maxi_vars.is_empty() && split.mini_vars.is_empty() {
        return Ok(dd::add_mask(z, avail));
    }

    // Trivial case 1: only maximizing coalition has action variables (`valTrivial` Max).
    if split.mini_vars.is_empty() {
        protected_add!(neg_inf, dd::add_const(f64::NEG_INFINITY));
        protected_add!(z_sent, dd::add_ite(avail, z, neg_inf.get()));
        protected_add!(
            maxed,
            dd::add_max_abstract(z_sent.get(), split.maxi_var_set())
        );
        return Ok(dd::add_mask(maxed.get(), active_states));
    }

    // Trivial case 2: only minimizing coalition has action variables (`valTrivial` Min).
    if split.maxi_vars.is_empty() {
        protected_add!(pos_inf, dd::add_const(f64::INFINITY));
        protected_add!(z_sent, dd::add_ite(avail, z, pos_inf.get()));
        protected_add!(
            minned,
            dd::add_min_abstract(z_sent.get(), split.mini_var_set())
        );
        return Ok(dd::add_mask(minned.get(), active_states));
    }

    // General two-coalition hybrid minimax path.
    let first_act_var = csg
        .first_act_var()
        .expect("non-empty coalition action vars imply first_act_var is Some");

    protected_add!(neg_inf, dd::add_const(f64::NEG_INFINITY));
    protected_add!(z_sent, dd::add_ite(avail, z, neg_inf.get()));

    if z_sent.get() == neg_inf.get() {
        return Ok(dd::add_zero());
    }

    // 1. Collect all unique action sub-ADD roots (`var >= first_act_var`).
    let roots = dd::add_find_action_roots(z_sent.get(), first_act_var);
    trace!(
        "hybridVal: found {} distinct matrix-game sub-ADDs",
        roots.len()
    );

    // 2. Extract dense matrix games and solve minimax values (in parallel on Lace when enabled).
    let solver = MicroLpMinimaxSolver;
    let all_act_vars = &csg.all_act_var_indices;
    let sentinel = neg_inf.get();
    let maxi_mask = split.maxi_mask;
    let mini_mask = split.mini_mask;

    let solved_values: Vec<Result<f64>> =
        if config.parallel_lp && roots.len() >= PARALLEL_LP_THRESHOLD {
            let slots = SyncResultSlots::new(roots.len());
            dd::lace_parallel_for(roots.len(), 1, |idx| {
                let res = extract_and_solve_action_root(
                    roots[idx],
                    all_act_vars,
                    sentinel,
                    maxi_mask,
                    mini_mask,
                    &solver,
                );
                // SAFETY: `lace_parallel_for` executes each `idx in 0..roots.len()` strictly once.
                unsafe {
                    slots.write(idx, res);
                }
            });
            slots.into_results()
        } else {
            roots
                .iter()
                .map(|&root| {
                    extract_and_solve_action_root(
                        root,
                        all_act_vars,
                        sentinel,
                        maxi_mask,
                        mini_mask,
                        &solver,
                    )
                })
                .collect()
        };

    let mut replacements: HashMap<AddNode, f64> = HashMap::with_capacity(roots.len());
    for (root, val_res) in roots.into_iter().zip(solved_values) {
        replacements.insert(root, val_res?);
    }

    // 3. Reconstruct the state ADD in parallel on Lace via Sylvan_mtbdd_uapply.
    let result = dd::add_substitute_subtrees(z_sent.get(), &replacements, first_act_var, sentinel);
    Ok(result)
}

/// Computes the probability ADD for `<<C>> Popt=? [X phi]`.
fn check_csg_next_probability_add(
    csg: &mut SymbolicCSG,
    phi: &Expr,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    protected_bdd!(
        phi_bdd,
        state_formula_to_bdd(&mut csg.state, &csg.info, phi)
    );
    protected_add!(phi_add, dd::bdd_to_add(phi_bdd.get()));
    protected_add!(
        phi_next,
        dd::add_compose_with_map(phi_add.get(), csg.state.curr_to_next_map())
    );
    protected_add!(
        vals,
        dd::add_matrix_multiply(csg.transitions(), phi_next.get(), csg.state.next_var_set())
    );

    val_min_max_hybrid(
        csg,
        vals.get(),
        csg.get_avail(),
        csg.get_reachable_bdd(),
        split,
        config,
    )
}

/// Builds restricted `T_?` for CSG Bellman backups over `s_question` (`s_question != 0`).
///
/// Soundness:
/// 1. On every iteration, `sol` is `0.0` outside `s_yes | s_question`, so restricting `T_?`
///    on `swap(s_yes | s_question, S -> S')` is exact with no fix-up.
/// 2. `val_min_max_hybrid` masks/replaces every `(s, a)` outside `avail_q`, so restricting
///    `T_?` on `avail_q` is exact and collapses unused state/action branches.
fn build_restricted_question_matrix(
    csg: &SymbolicCSG,
    s_yes: BddNode,
    s_question: BddNode,
    avail_q: BddNode,
    config: CheckConfig,
) -> AddNode {
    debug_assert_ne!(s_question, dd::bdd_zero());
    debug_assert_ne!(avail_q, dd::bdd_zero());

    protected_add!(t_question, dd::add_mask(csg.transitions(), s_question));

    if config.use_restrict {
        protected_bdd!(active_states, dd::bdd_or(s_yes, s_question));
        protected_bdd!(
            active_next,
            dd::bdd_swap_variables(active_states.get(), csg.state.curr_to_next_map())
        );
        t_question.replace(dd::add_restrict(t_question.get(), active_next.get()));
        t_question.replace(dd::add_restrict(t_question.get(), avail_q));
    }

    t_question.get()
}

/// Computes the probability ADD for `<<C>> Popt=? [phi1 U<=k phi2]`.
fn check_csg_bounded_until_probability_add(
    csg: &mut SymbolicCSG,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    info!("Checking CSG bounded until with bound k={}", k);

    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut csg.state, &csg.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut csg.state, &csg.info, phi2)
    );
    protected_add!(s_yes_add, dd::bdd_to_add(phi2_bdd.get()));

    protected_bdd!(not_phi2, dd::bdd_not(phi2_bdd.get()));
    protected_bdd!(s_question, dd::bdd_and(phi1_bdd.get(), not_phi2.get()));

    if k == 0 || s_question.get() == dd::bdd_zero() {
        return Ok(s_yes_add.get());
    }

    protected_bdd!(avail_q, dd::bdd_and(s_question.get(), csg.get_avail()));
    protected_add!(
        t_question,
        build_restricted_question_matrix(
            csg,
            phi2_bdd.get(),
            s_question.get(),
            avail_q.get(),
            config,
        )
    );

    protected_add!(res_add, s_yes_add.get());
    protected_add!(renamed);
    protected_add!(vals);
    protected_add!(stepped);

    for i in 1..=k {
        trace!("CSG bounded-until iteration {}/{}", i, k);
        renamed.replace(dd::add_compose_with_map(
            res_add.get(),
            csg.state.curr_to_next_map(),
        ));
        vals.replace(dd::add_matrix_multiply(
            t_question.get(),
            renamed.get(),
            csg.state.next_var_set(),
        ));
        stepped.replace(val_min_max_hybrid(
            csg,
            vals.get(),
            avail_q.get(),
            s_question.get(),
            split,
            config,
        )?);
        res_add.set(dd::add_plus(stepped.get(), s_yes_add.get()));
    }

    Ok(res_add.get())
}

/// Qualitative precomputation `Prob1` (`<<Max>> Pmax=1 [remain U target]`):
/// computes `nu y. mu x. ((Apre_Max(y, x) & remain) | target)`.
///
/// Hoists `A_Y` out of the inner fixpoint and projects `Act_max` out once per outer
/// iteration via `R_Y(s, b, s') = Exists a. (A_Y(s, a) & T_01(s, a, b, s'))`, so the
/// inner least-fixpoint loop operates purely over `(S, Act_min, S')`.
fn prob1_csg(
    csg: &SymbolicCSG,
    remain: BddNode,
    target: BddNode,
    maxi_var_set: VarSet,
    mini_var_set: VarSet,
    config: CheckConfig,
) -> BddNode {
    let reachable = csg.get_reachable_bdd();
    protected_bdd!(remain_r, dd::bdd_and(remain, reachable));
    protected_bdd!(target_r, dd::bdd_and(target, reachable));

    if target_r.get() == dd::bdd_zero() {
        return dd::bdd_zero();
    }

    protected_bdd!(not_target, dd::bdd_not(target_r.get()));
    protected_bdd!(active_curr, dd::bdd_and(remain_r.get(), not_target.get()));
    if active_curr.get() == dd::bdd_zero() {
        return target_r.get();
    }

    let avail = csg.get_avail();
    protected_bdd!(avail_maxi, dd::bdd_exists_abstract(avail, mini_var_set));
    protected_bdd!(avail_mini, dd::bdd_exists_abstract(avail, maxi_var_set));

    // Outer transition BDD: restrict ONLY on current states `active_curr` (never on S'
    // because `ForAll s'. (T_01 => Y(s'))` quantifies universally over all S').
    protected_bdd!(
        t01_outer,
        if config.use_restrict {
            dd::bdd_restrict(csg.get_transitions_01(), active_curr.get())
        } else {
            csg.get_transitions_01()
        }
    );

    // Care sets for restricting `R_Y(s, b, s')` inside the inner existential loop.
    protected_bdd!(inner_next_care);
    protected_bdd!(avail_mini_active);
    if config.use_restrict {
        protected_bdd!(inner_states, dd::bdd_or(target_r.get(), active_curr.get()));
        inner_next_care.replace(dd::bdd_swap_variables(
            inner_states.get(),
            csg.state.curr_to_next_map(),
        ));
        avail_mini_active.replace(dd::bdd_and(avail_mini.get(), active_curr.get()));
    }

    protected_bdd!(y, reachable);
    protected_bdd!(y_next);
    protected_bdd!(all_next_in_y);
    protected_bdd!(for_all_mini_y);
    protected_bdd!(a_y);
    protected_bdd!(r_y);

    protected_bdd!(x);
    protected_bdd!(x_next);
    protected_bdd!(b_x);
    protected_bdd!(apre);
    protected_bdd!(step_active);

    let mut outer_iters = 0usize;
    let mut inner_iters_total = 0usize;

    loop {
        outer_iters += 1;

        // Hoisted outer step (computed once per outer Y iteration):
        //   all_next_in_y(s, a, b) = ForAll s'. (T_01(s, a, b, s') => Y(s'))
        //   A_Y(s, a) = avail_maxi(s, a) & ForAll b. (avail_mini(s, b) => all_next_in_y(s, a, b))
        //   R_Y(s, b, s') = Exists a. (A_Y(s, a) & T_01(s, a, b, s'))
        y_next.replace(dd::bdd_swap_variables(
            y.get(),
            csg.state.curr_to_next_map(),
        ));
        all_next_in_y.replace(dd::bdd_implies_then_forallabs(
            t01_outer.get(),
            y_next.get(),
            csg.state.next_var_set(),
        ));
        for_all_mini_y.replace(dd::bdd_implies_then_forallabs(
            avail_mini.get(),
            all_next_in_y.get(),
            mini_var_set,
        ));
        a_y.replace(dd::bdd_and(avail_maxi.get(), for_all_mini_y.get()));
        r_y.replace(dd::bdd_and_then_existsabs(
            a_y.get(),
            t01_outer.get(),
            maxi_var_set,
        ));

        if config.use_restrict {
            r_y.replace(dd::bdd_restrict(r_y.get(), inner_next_care.get()));
            r_y.replace(dd::bdd_restrict(r_y.get(), avail_mini_active.get()));
        }

        // Inner least fixpoint over X (only touches S, Act_min, S'):
        //   B_X(s, b) = Exists s'. (R_Y(s, b, s') & X(s'))
        //   Apre(s) = ForAll b. (avail_mini(s, b) => B_X(s, b))
        //   X <- target | (active_curr & Apre)
        x.replace(target_r.get());
        loop {
            inner_iters_total += 1;
            x_next.replace(dd::bdd_swap_variables(
                x.get(),
                csg.state.curr_to_next_map(),
            ));
            b_x.replace(dd::bdd_and_then_existsabs(
                r_y.get(),
                x_next.get(),
                csg.state.next_var_set(),
            ));
            apre.replace(dd::bdd_implies_then_forallabs(
                avail_mini.get(),
                b_x.get(),
                mini_var_set,
            ));
            step_active.replace(dd::bdd_and(active_curr.get(), apre.get()));
            let new_x = dd::bdd_or(target_r.get(), step_active.get());

            if new_x == x.get() {
                break;
            }
            x.set(new_x);
        }

        if x.get() == y.get() {
            debug!(
                "CSG prob1 converged in {} outer / {} total inner iterations",
                outer_iters, inner_iters_total
            );
            return y.get();
        }
        y.replace(x.get());
    }
}

/// Qualitative precomputation `Prob0` (`<<Max>> Pmax=0 [remain U target]`):
/// union of:
/// 1. `<<Min>> Pmax=1 [G !target]` (greatest fixpoint), and
/// 2. `<<Min>> Pmax=1 [!target U (!remain & !target)]` (skipped when `!remain & !target == 0`).
fn prob0_csg(
    csg: &SymbolicCSG,
    remain: BddNode,
    target: BddNode,
    maxi_var_set: VarSet,
    mini_var_set: VarSet,
    config: CheckConfig,
) -> BddNode {
    let reachable = csg.get_reachable_bdd();
    protected_bdd!(remain_r, dd::bdd_and(remain, reachable));
    protected_bdd!(target_r, dd::bdd_and(target, reachable));

    protected_bdd!(not_target, dd::bdd_not(target_r.get()));
    protected_bdd!(not_target_r, dd::bdd_and(reachable, not_target.get()));
    if not_target_r.get() == dd::bdd_zero() {
        return dd::bdd_zero();
    }

    let avail = csg.get_avail();
    protected_bdd!(avail_maxi, dd::bdd_exists_abstract(avail, mini_var_set));
    protected_bdd!(avail_mini, dd::bdd_exists_abstract(avail, maxi_var_set));

    // Restrict T_01 ONLY on current states `not_target_r` (never on S' because of ForAll s').
    protected_bdd!(
        t01_care,
        if config.use_restrict {
            dd::bdd_restrict(csg.get_transitions_01(), not_target_r.get())
        } else {
            csg.get_transitions_01()
        }
    );

    // Part 1: <<Min>> Pmax=1 [G !target]
    protected_bdd!(p0, not_target_r.get());
    protected_bdd!(p0_next);
    protected_bdd!(all_next_in_p0);
    protected_bdd!(for_all_max);
    protected_bdd!(pre_min);

    let mut iters = 0usize;
    loop {
        iters += 1;
        p0_next.replace(dd::bdd_swap_variables(
            p0.get(),
            csg.state.curr_to_next_map(),
        ));
        all_next_in_p0.replace(dd::bdd_implies_then_forallabs(
            t01_care.get(),
            p0_next.get(),
            csg.state.next_var_set(),
        ));
        for_all_max.replace(dd::bdd_implies_then_forallabs(
            avail_maxi.get(),
            all_next_in_p0.get(),
            maxi_var_set,
        ));
        pre_min.replace(dd::bdd_and_then_existsabs(
            avail_mini.get(),
            for_all_max.get(),
            mini_var_set,
        ));
        let new_p0 = dd::bdd_and(p0.get(), pre_min.get());
        if new_p0 == p0.get() {
            debug!(
                "CSG prob0 safety fixpoint converged in {} iterations",
                iters
            );
            break;
        }
        p0.set(new_p0);
    }

    // Part 2: <<Min>> Pmax=1 [!target U (!remain & !target)]
    // Skipped completely when `!remain & !target == 0` (always true for `F phi`).
    protected_bdd!(not_remain, dd::bdd_not(remain_r.get()));
    protected_bdd!(target2, dd::bdd_and(not_target_r.get(), not_remain.get()));
    if target2.get() != dd::bdd_zero() {
        protected_bdd!(
            part2,
            prob1_csg(
                csg,
                not_target_r.get(),
                target2.get(),
                mini_var_set,
                maxi_var_set,
                config,
            )
        );
        p0.set(dd::bdd_or(p0.get(), part2.get()));
    }

    p0.get()
}

/// Runs CSG minimax value iteration on `s_question`, returning the probability ADD.
fn solve_csg_value_iteration(
    csg: &SymbolicCSG,
    s_yes: BddNode,
    s_question: BddNode,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    protected_add!(s_yes_add, dd::bdd_to_add(s_yes));
    if s_question == dd::bdd_zero() {
        return Ok(s_yes_add.get());
    }

    protected_bdd!(avail_q, dd::bdd_and(s_question, csg.get_avail()));
    protected_add!(
        t_question,
        build_restricted_question_matrix(csg, s_yes, s_question, avail_q.get(), config)
    );

    protected_add!(sol, s_yes_add.get());
    protected_add!(sol_next);
    protected_add!(vals);
    protected_add!(step);
    protected_add!(sol_prime);

    let mut iterations = 0usize;
    loop {
        iterations += 1;
        sol_next.replace(dd::add_compose_with_map(
            sol.get(),
            csg.state.curr_to_next_map(),
        ));
        vals.replace(dd::add_matrix_multiply(
            t_question.get(),
            sol_next.get(),
            csg.state.next_var_set(),
        ));
        step.replace(val_min_max_hybrid(
            csg,
            vals.get(),
            avail_q.get(),
            s_question,
            split,
            config,
        )?);
        sol_prime.replace(dd::add_plus(step.get(), s_yes_add.get()));

        if dd::add_equal_sup_norm(sol.get(), sol_prime.get(), dd::epsilon()) {
            info!("CSG value iteration converged in {} iterations", iterations);
            return Ok(sol_prime.get());
        }

        sol.set(sol_prime.get());
    }
}

/// Verifies post-solve partition, boundary, and unrestricted minimax Bellman residual invariants.
fn verify_csg_unbounded_until_solution(
    csg: &SymbolicCSG,
    s_no: BddNode,
    s_yes: BddNode,
    s_question: BddNode,
    split: &CoalitionSplit,
    sol: AddNode,
    config: CheckConfig,
) -> Result<()> {
    let reachable = csg.get_reachable_bdd();
    let tol = INVARIANT_TOLERANCE_MULTIPLIER * dd::epsilon();

    // 1. State-partition invariants: S_no, S_yes, S_? pairwise disjoint & union == reachable.
    assert_eq!(
        dd::bdd_and(s_no, s_yes),
        dd::bdd_zero(),
        "CSG unbounded-until partition: S_no and S_yes must be disjoint"
    );
    assert_eq!(
        dd::bdd_and(s_no, s_question),
        dd::bdd_zero(),
        "CSG unbounded-until partition: S_no and S_? must be disjoint"
    );
    assert_eq!(
        dd::bdd_and(s_yes, s_question),
        dd::bdd_zero(),
        "CSG unbounded-until partition: S_yes and S_? must be disjoint"
    );
    protected_bdd!(no_or_yes, dd::bdd_or(s_no, s_yes));
    protected_bdd!(union_all, dd::bdd_or(no_or_yes.get(), s_question));
    assert_eq!(
        union_all.get(),
        reachable,
        "CSG unbounded-until partition: S_no | S_yes | S_? must equal reachable"
    );

    // 2. Boundary invariants: sol == 0 on S_no and sol == 1 on S_yes.
    protected_add!(zero, dd::add_const(0.0));
    protected_add!(sol_no, dd::add_mask(sol, s_no));
    assert!(
        dd::add_equal_sup_norm(sol_no.get(), zero.get(), tol),
        "CSG unbounded-until solution must be 0.0 on S_no (tol={tol})"
    );
    protected_add!(expected_yes, dd::bdd_to_add(s_yes));
    protected_add!(sol_yes, dd::add_mask(sol, s_yes));
    assert!(
        dd::add_equal_sup_norm(sol_yes.get(), expected_yes.get(), tol),
        "CSG unbounded-until solution must be 1.0 on S_yes (tol={tol})"
    );

    // 3. Unrestricted one-step minimax Bellman residual on S_?.
    if s_question != dd::bdd_zero() {
        protected_bdd!(avail_q, dd::bdd_and(s_question, csg.get_avail()));
        protected_add!(
            sol_next,
            dd::add_compose_with_map(sol, csg.state.curr_to_next_map())
        );
        protected_add!(
            vals,
            dd::add_matrix_multiply(csg.transitions(), sol_next.get(), csg.state.next_var_set())
        );
        protected_add!(
            backup,
            val_min_max_hybrid(csg, vals.get(), avail_q.get(), s_question, split, config)?
        );
        protected_add!(sol_q, dd::add_mask(sol, s_question));
        assert!(
            dd::add_equal_sup_norm(sol_q.get(), backup.get(), tol),
            "CSG unbounded-until minimax Bellman residual exceeded tolerance {tol} on S_?"
        );
    }

    Ok(())
}

/// Computes the probability ADD for `<<C>> Popt=? [phi1 U phi2]`.
fn check_csg_unbounded_until_probability_add(
    csg: &mut SymbolicCSG,
    phi1: &Expr,
    phi2: &Expr,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    info!("Checking CSG unbounded until");
    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut csg.state, &csg.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut csg.state, &csg.info, phi2)
    );

    let reachable = csg.get_reachable_bdd();
    protected_bdd!(s_no);
    protected_bdd!(s_yes);
    protected_bdd!(s_question);

    if phi2_bdd.get() == dd::bdd_zero() {
        s_no.replace(reachable);
        s_yes.replace(dd::bdd_zero());
        s_question.replace(dd::bdd_zero());
    } else if phi1_bdd.get() == dd::bdd_zero() {
        protected_bdd!(not_phi2, dd::bdd_not(phi2_bdd.get()));
        s_yes.replace(phi2_bdd.get());
        s_no.replace(dd::bdd_and(reachable, not_phi2.get()));
        s_question.replace(dd::bdd_zero());
    } else {
        s_no.replace(prob0_csg(
            csg,
            phi1_bdd.get(),
            phi2_bdd.get(),
            split.maxi_var_set(),
            split.mini_var_set(),
            config,
        ));
        s_yes.replace(prob1_csg(
            csg,
            phi1_bdd.get(),
            phi2_bdd.get(),
            split.maxi_var_set(),
            split.mini_var_set(),
            config,
        ));
        protected_bdd!(no_or_yes, dd::bdd_or(s_no.get(), s_yes.get()));
        protected_bdd!(not_no_or_yes, dd::bdd_not(no_or_yes.get()));
        s_question.replace(dd::bdd_and(reachable, not_no_or_yes.get()));
    }

    let num_curr = csg.state.curr_var_indices.len() as u32;
    info!(
        "CSG precomputation: S_yes={}, S_no={}, S_?={}",
        dd::bdd_count_minterms(s_yes.get(), num_curr),
        dd::bdd_count_minterms(s_no.get(), num_curr),
        dd::bdd_count_minterms(s_question.get(), num_curr)
    );

    protected_add!(
        sol,
        solve_csg_value_iteration(csg, s_yes.get(), s_question.get(), split, config)?
    );
    if config.check_invariants {
        verify_csg_unbounded_until_solution(
            csg,
            s_no.get(),
            s_yes.get(),
            s_question.get(),
            split,
            sol.get(),
            config,
        )?;
    }

    Ok(sol.get())
}

/// Computes the probability ADD for `<<C>> Popt=? [phi1 R<=k phi2]` via coalition duality:
/// `1 - dual([!phi1 U<=k !phi2])` (masked to `reachable`).
fn check_csg_bounded_release_probability_add(
    csg: &mut SymbolicCSG,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    info!("Checking CSG bounded release with bound k={}", k);
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);
    let dual_split = split.flipped();

    protected_add!(
        dual,
        check_csg_bounded_until_probability_add(csg, &not_phi1, &not_phi2, k, &dual_split, config)?
    );
    protected_add!(one, dd::add_const(1.0));
    protected_add!(diff, dd::add_minus(one.get(), dual.get()));
    Ok(dd::add_mask(diff.get(), csg.get_reachable_bdd()))
}

/// Computes the probability ADD for `<<C>> Popt=? [phi1 R phi2]` via coalition duality:
/// `1 - dual([!phi1 U !phi2])` (masked to `reachable`).
fn check_csg_unbounded_release_probability_add(
    csg: &mut SymbolicCSG,
    phi1: &Expr,
    phi2: &Expr,
    split: &CoalitionSplit,
    config: CheckConfig,
) -> Result<AddNode> {
    info!("Checking CSG unbounded release");
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);
    let dual_split = split.flipped();

    protected_add!(
        dual,
        check_csg_unbounded_until_probability_add(csg, &not_phi1, &not_phi2, &dual_split, config)?
    );
    protected_add!(one, dd::add_const(1.0));
    protected_add!(diff, dd::add_minus(one.get(), dual.get()));
    Ok(dd::add_mask(diff.get(), csg.get_reachable_bdd()))
}

/// Computes the probability ADD over current states for one CSG property using `config`.
///
/// Returns `Ok(None)` for unsupported property kinds (reward or nonzero-sum queries).
/// Callers must root the returned `AddNode` across subsequent Sylvan calls (e.g., `protected_add!`).
pub fn evaluate_csg_property_add_with_config(
    csg: &mut SymbolicCSG,
    property: &CSGProperty,
    config: CheckConfig,
) -> Result<Option<AddNode>> {
    let (coalition, dir, path) = match property {
        CSGProperty::MaxProbQuery { coalition, path } => (coalition, OptDir::Max, path),
        CSGProperty::MinProbQuery { coalition, path } => (coalition, OptDir::Min, path),
        CSGProperty::RewardQuery(_) | CSGProperty::NonZeroSumQuery(_) => return Ok(None),
    };

    let players = match coalition {
        Coalition::Resolved(players) => players.as_slice(),
        _ => bail!("CSG coalition must be resolved by analyse_csg before model checking"),
    };

    let split = CoalitionSplit::new(csg, players, dir);

    match path {
        PathFormula::Next(phi) => {
            info!("Checking CSG {} next property: {}", dir.label(), property);
            Ok(Some(check_csg_next_probability_add(
                csg, phi, &split, config,
            )?))
        }
        PathFormula::Until {
            lhs,
            rhs,
            bound: Some(k_expr),
        } => {
            let k = parse_non_negative_bound(k_expr, "Bounded-until")?;
            info!(
                "Checking CSG {} bounded-until property: {}",
                dir.label(),
                property
            );
            Ok(Some(check_csg_bounded_until_probability_add(
                csg, lhs, rhs, k, &split, config,
            )?))
        }
        PathFormula::Until {
            lhs,
            rhs,
            bound: None,
        } => {
            info!(
                "Checking CSG {} unbounded-until property: {}",
                dir.label(),
                property
            );
            Ok(Some(check_csg_unbounded_until_probability_add(
                csg, lhs, rhs, &split, config,
            )?))
        }
        PathFormula::Release {
            lhs,
            rhs,
            bound: Some(k_expr),
        } => {
            let k = parse_non_negative_bound(k_expr, "Bounded-release")?;
            info!(
                "Checking CSG {} bounded-release property: {}",
                dir.label(),
                property
            );
            Ok(Some(check_csg_bounded_release_probability_add(
                csg, lhs, rhs, k, &split, config,
            )?))
        }
        PathFormula::Release {
            lhs,
            rhs,
            bound: None,
        } => {
            info!(
                "Checking CSG {} unbounded-release property: {}",
                dir.label(),
                property
            );
            Ok(Some(check_csg_unbounded_release_probability_add(
                csg, lhs, rhs, &split, config,
            )?))
        }
    }
}

/// Evaluates one CSG property at the single initial state using `config`.
pub fn evaluate_csg_property_at_initial_state_with_config(
    csg: &mut SymbolicCSG,
    property: &CSGProperty,
    config: CheckConfig,
) -> Result<PropertyEvaluation> {
    let init = csg.get_init_bdd();
    match evaluate_csg_property_add_with_config(csg, property, config)? {
        Some(probability_add_raw) => {
            protected_add!(probability_add, probability_add_raw);
            let value = evaluate_add_in_initial_state(&csg.state, init, probability_add.get());
            debug!("Computed {} at initial state: {}", property, value);
            Ok(PropertyEvaluation::Probability(value))
        }
        None => match property {
            CSGProperty::RewardQuery(_) => Ok(PropertyEvaluation::Unsupported(
                "CSG reward properties are not supported yet",
            )),
            CSGProperty::NonZeroSumQuery(_) => Ok(PropertyEvaluation::Unsupported(
                "CSG nonzero-sum equilibrium properties are not supported yet",
            )),
            _ => unreachable!("probabilistic CSG query always yields Some(ADD)"),
        },
    }
}

/// Evaluates one CSG property at the single initial state with default [`CheckConfig`].
pub fn evaluate_csg_property_at_initial_state(
    csg: &mut SymbolicCSG,
    property: &CSGProperty,
) -> Result<PropertyEvaluation> {
    evaluate_csg_property_at_initial_state_with_config(csg, property, CheckConfig::default())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::analyze::analyse_csg;
    use crate::constr_symbolic::build_symbolic_csg;
    use crate::parser::{parse_csg, parse_csg_props};

    /// Direct textbook `Apre_C(Y, X)` reference implementation (without `A_Y` hoisting,
    /// `R_Y` projection, or `bdd_restrict`) used to validate `prob1_csg`.
    fn prob1_csg_textbook_reference(
        csg: &SymbolicCSG,
        remain: BddNode,
        target: BddNode,
        maxi_var_set: VarSet,
        mini_var_set: VarSet,
    ) -> BddNode {
        let reachable = csg.get_reachable_bdd();
        protected_bdd!(remain_r, dd::bdd_and(remain, reachable));
        protected_bdd!(target_r, dd::bdd_and(target, reachable));

        let avail = csg.get_avail();
        protected_bdd!(avail_maxi, dd::bdd_exists_abstract(avail, mini_var_set));
        protected_bdd!(avail_mini, dd::bdd_exists_abstract(avail, maxi_var_set));
        let t01 = csg.get_transitions_01();

        protected_bdd!(y, reachable);
        protected_bdd!(x);
        protected_bdd!(y_next);
        protected_bdd!(x_next);
        protected_bdd!(all_in_y);
        protected_bdd!(a_y);
        protected_bdd!(reaches_x);
        protected_bdd!(a_and_x);
        protected_bdd!(exists_a);
        protected_bdd!(b_x);
        protected_bdd!(apre);
        protected_bdd!(remain_and_apre);

        loop {
            x.replace(target_r.get());
            loop {
                // A_Y(s, a) = avail_maxi & ForAll b. (avail_mini => ForAll s'. (T01 => Y(s')))
                y_next.replace(dd::bdd_swap_variables(
                    y.get(),
                    csg.state.curr_to_next_map(),
                ));
                all_in_y.replace(dd::bdd_implies_then_forallabs(
                    t01,
                    y_next.get(),
                    csg.state.next_var_set(),
                ));
                a_y.replace(dd::bdd_and(
                    avail_maxi.get(),
                    dd::bdd_implies_then_forallabs(avail_mini.get(), all_in_y.get(), mini_var_set),
                ));

                // B_X(s, b) = avail_mini & Exists a. (A_Y(s, a) & Exists s'. (T01 & X(s')))
                x_next.replace(dd::bdd_swap_variables(
                    x.get(),
                    csg.state.curr_to_next_map(),
                ));
                reaches_x.replace(dd::bdd_and_then_existsabs(
                    t01,
                    x_next.get(),
                    csg.state.next_var_set(),
                ));
                a_and_x.replace(dd::bdd_and(a_y.get(), reaches_x.get()));
                exists_a.replace(dd::bdd_exists_abstract(a_and_x.get(), maxi_var_set));
                b_x.replace(dd::bdd_and(avail_mini.get(), exists_a.get()));

                // Apre(s) = ForAll b. (avail_mini => B_X)
                apre.replace(dd::bdd_implies_then_forallabs(
                    avail_mini.get(),
                    b_x.get(),
                    mini_var_set,
                ));
                remain_and_apre.replace(dd::bdd_and(remain_r.get(), apre.get()));
                let new_x = dd::bdd_or(target_r.get(), remain_and_apre.get());
                if new_x == x.get() {
                    break;
                }
                x.set(new_x);
            }
            if x.get() == y.get() {
                return y.get();
            }
            y.replace(x.get());
        }
    }

    #[test]
    fn csg_precomputations_restrict_and_hoisted_ry_equivalence() {
        // 3-state, 2-player matching-pennies-style reachability/safety CSG exercising
        // mixed-strategy almost-sure reachability (prob1), safety (prob0 part 1),
        // and non-trivial `remain` exit (prob0 part 2).
        let model = r#"
            csg
            player p1 m1 endplayer
            player p2 m2 endplayer

            module m1
                s : [0..3] init 0;
                [a1, b1] s=0 -> 0.5 : (s'=1) + 0.5 : (s'=0);
                [a1, b2] s=0 -> (s'=0);
                [a2, b1] s=0 -> (s'=0);
                [a2, b2] s=0 -> 0.5 : (s'=1) + 0.5 : (s'=2);
                [a1, b1] s=1 -> (s'=3);
                [a1, b2] s=1 -> (s'=0);
                [a2, b1] s=1 -> (s'=2);
                [a2, b2] s=1 -> (s'=3);
                [done1] s>=2 -> true;
            endmodule

            module m2
                [b1] s<2 -> true;
                [b2] s<2 -> true;
                [done2] s>=2 -> true;
            endmodule
        "#;
        let props = r#"
            <<p1>> Pmax=? [ F s=3 ]
            <<p1>> Pmin=? [ F s=3 ]
            <<p1>> Pmax=? [ s!=2 U s=3 ]
            <<p1>> Pmax=? [ s=0 U s=1 ]
            <<p1, p2>> Pmax=? [ s!=2 U s=3 ]
            <<>> Pmax=? [ s!=2 U s=3 ]
        "#;

        let mut ast = parse_csg(model).expect("parse CSG");
        let (mut prop_consts, mut parsed_props) = parse_csg_props(props).expect("parse props");
        ast.constants.append(&mut prop_consts);
        ast.properties.append(&mut parsed_props);
        let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse CSG");
        let mut csg = build_symbolic_csg(ast, info);

        let on = CheckConfig {
            use_restrict: true,
            check_invariants: true,
            parallel_lp: true,
        };
        let off = CheckConfig {
            use_restrict: false,
            check_invariants: true,
            parallel_lp: false,
        };

        let properties = csg.ast.properties.clone();
        for prop in &properties {
            let (coalition, dir, path) = match prop {
                CSGProperty::MaxProbQuery { coalition, path } => (coalition, OptDir::Max, path),
                CSGProperty::MinProbQuery { coalition, path } => (coalition, OptDir::Min, path),
                _ => continue,
            };
            let players = match coalition {
                Coalition::Resolved(p) => p.as_slice(),
                _ => panic!("unresolved coalition"),
            };
            let split = CoalitionSplit::new(&csg, players, dir);
            let PathFormula::Until {
                lhs,
                rhs,
                bound: None,
            } = path
            else {
                continue;
            };

            protected_bdd!(
                remain_bdd,
                state_formula_to_bdd(&mut csg.state, &csg.info, lhs)
            );
            protected_bdd!(
                target_bdd,
                state_formula_to_bdd(&mut csg.state, &csg.info, rhs)
            );

            protected_bdd!(
                p0_on,
                prob0_csg(
                    &csg,
                    remain_bdd.get(),
                    target_bdd.get(),
                    split.maxi_var_set(),
                    split.mini_var_set(),
                    on,
                )
            );
            protected_bdd!(
                p0_off,
                prob0_csg(
                    &csg,
                    remain_bdd.get(),
                    target_bdd.get(),
                    split.maxi_var_set(),
                    split.mini_var_set(),
                    off,
                )
            );
            assert_eq!(
                p0_on.get(),
                p0_off.get(),
                "prob0_csg restrict mismatch for {prop}"
            );

            protected_bdd!(
                p1_on,
                prob1_csg(
                    &csg,
                    remain_bdd.get(),
                    target_bdd.get(),
                    split.maxi_var_set(),
                    split.mini_var_set(),
                    on,
                )
            );
            protected_bdd!(
                p1_off,
                prob1_csg(
                    &csg,
                    remain_bdd.get(),
                    target_bdd.get(),
                    split.maxi_var_set(),
                    split.mini_var_set(),
                    off,
                )
            );
            protected_bdd!(
                p1_ref,
                prob1_csg_textbook_reference(
                    &csg,
                    remain_bdd.get(),
                    target_bdd.get(),
                    split.maxi_var_set(),
                    split.mini_var_set(),
                )
            );
            assert_eq!(
                p1_on.get(),
                p1_off.get(),
                "prob1_csg restrict mismatch for {prop}"
            );
            assert_eq!(
                p1_on.get(),
                p1_ref.get(),
                "prob1_csg hoisted/R_Y mismatch vs textbook Apre_C for {prop}"
            );
        }
    }
}
