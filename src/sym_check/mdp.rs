//! Symbolic probabilistic model checking for MDP path properties (`Pmin=?` / `Pmax=?`).
//!
//! Follows Dave Parker's PhD thesis (Chapter 5, Sections 5.1--5.3) for the core
//! algorithms, combined with Coudert--Madre `(MT)BDD` restrict optimizations
//! (see `docs/dd_restrict.md`) inside hot fixpoint and Bellman loops:
//! - Next (`X phi`): matrix-vector multiply + `max` / masked `min` over `nd_var_set`
//! - Bounded Until (`phi1 U<=k phi2`): `k`-step Bellman backup with `add_restrict`
//! - Unbounded Until (`phi1 U phi2`): BDD precomputations (`Prob0A`/`Prob1E` for `Pmax`,
//!   `Prob0E`/`Prob1A` for `Pmin`) with `bdd_restrict` + value iteration on `S_?`
//! - Release (`phi1 R phi2`, `phi1 R<=k phi2`, `G`, `G<=k`): duality flipping `Max <-> Min`

use anyhow::Result;
use tracing::{debug, info, trace};

use crate::ast::{Expr, MDPProperty, PathFormula};
use crate::dd_manager::dd;
use crate::dd_manager::{AddNode, BddNode, VarSet};
use crate::sym_check::{
    CheckConfig, INVARIANT_TOLERANCE_MULTIPLIER, PropertyEvaluation, evaluate_add_in_initial_state,
    negate_expr, parse_non_negative_bound, state_formula_to_bdd,
};
use crate::symbolic_mdp::SymbolicMDP;
use crate::{protected_add, protected_bdd};

/// Optimization direction over MDP adversaries / schedulers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptDir {
    Min,
    Max,
}

impl OptDir {
    fn flip(self) -> Self {
        match self {
            OptDir::Min => OptDir::Max,
            OptDir::Max => OptDir::Min,
        }
    }

    fn label(self) -> &'static str {
        match self {
            OptDir::Min => "Pmin",
            OptDir::Max => "Pmax",
        }
    }
}

/// Resolves nondeterminism over `nd_var_set` on `active_states`.
///
/// Both directions fix up any don't-care values outside `valid_active_choices`
/// (from `add_restrict(..., m_question)`):
/// - `Max`: masks `vals` to `valid_active_choices` (`0.0` elsewhere) before
///   `add_max_abstract`; since every `(s, a)` with `s not in active_states` is
///   `0.0`, the result is automatically `0.0` outside `active_states`.
/// - `Min`: replaces invalid `(s, a)` with finite sentinel `2.0` (> max prob `1.0`)
///   before `add_min_abstract`, then masks to `active_states`.
fn resolve_nd_choice(
    vals: AddNode,
    valid_active_choices: BddNode,
    active_states: BddNode,
    nd_var_set: VarSet,
    nd_var_count: u32,
    dir: OptDir,
) -> AddNode {
    if nd_var_count == 0 {
        return dd::add_mask(vals, active_states);
    }

    match dir {
        OptDir::Max => {
            protected_add!(vals_masked, dd::add_mask(vals, valid_active_choices));
            dd::add_max_abstract(vals_masked.get(), nd_var_set)
        }
        OptDir::Min => {
            protected_add!(sentinel, dd::add_const(2.0));
            protected_add!(
                vals_safe,
                dd::add_ite(valid_active_choices, vals, sentinel.get())
            );
            protected_add!(minned, dd::add_min_abstract(vals_safe.get(), nd_var_set));
            dd::add_mask(minned.get(), active_states)
        }
    }
}

/// Computes the probability ADD for `Popt=? [X phi]`.
fn check_next_probability_add(mdp: &mut SymbolicMDP, phi: &Expr, dir: OptDir) -> AddNode {
    protected_bdd!(
        phi_bdd,
        state_formula_to_bdd(&mut mdp.state, &mdp.info, phi)
    );
    protected_add!(phi_add, dd::bdd_to_add(phi_bdd.get()));
    protected_add!(
        phi_next,
        dd::add_compose_with_map(phi_add.get(), mdp.state.curr_to_next_map())
    );

    protected_add!(
        vals,
        dd::add_matrix_multiply(mdp.transitions(), phi_next.get(), mdp.state.next_var_set(),)
    );

    resolve_nd_choice(
        vals.get(),
        mdp.get_valid_choices(),
        mdp.get_reachable_bdd(),
        mdp.nd_var_set(),
        mdp.nd_variable_count(),
        dir,
    )
}

/// Builds restricted `T_?` for Bellman backups over `s_question` (`s_question != 0`).
///
/// Soundness (see `docs/dd_restrict.md`):
/// 1. On every iteration, `res` is `0.0` outside `s_yes | s_question`, so restricting
///    `T_?` on `active_next = swap(s_yes | s_question, S -> S')` is exact with no fix-up.
/// 2. `resolve_nd_choice` discards every `(s, a)` outside `m_question` (via `add_mask`
///    for `Max` and `add_ite(..., 2.0)` for `Min`), so restricting `T_?` on `m_question`
///    is exact for both `Max` and `Min` and collapses unused nondeterministic branches.
fn build_restricted_question_matrix(
    mdp: &SymbolicMDP,
    s_yes: BddNode,
    s_question: BddNode,
    m_question: BddNode,
    config: CheckConfig,
) -> AddNode {
    debug_assert_ne!(s_question, dd::bdd_zero());
    debug_assert_ne!(m_question, dd::bdd_zero());

    protected_add!(s_question_add, dd::bdd_to_add(s_question));
    protected_add!(
        t_question,
        dd::add_times(s_question_add.get(), mdp.transitions())
    );

    if config.use_restrict {
        protected_bdd!(active_states, dd::bdd_or(s_yes, s_question));
        protected_bdd!(
            active_next,
            dd::bdd_swap_variables(active_states.get(), mdp.state.curr_to_next_map())
        );
        t_question.replace(dd::add_restrict(t_question.get(), active_next.get()));
        t_question.replace(dd::add_restrict(t_question.get(), m_question));
    }

    t_question.get()
}

/// Computes the probability ADD for `Popt=? [phi1 U<=k phi2]`.
fn check_bounded_until_probability_add(
    mdp: &mut SymbolicMDP,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    dir: OptDir,
    config: CheckConfig,
) -> AddNode {
    info!(
        "Checking MDP {} bounded until with bound k={}",
        dir.label(),
        k
    );

    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut mdp.state, &mdp.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut mdp.state, &mdp.info, phi2)
    );
    protected_add!(s_yes_add, dd::bdd_to_add(phi2_bdd.get()));

    protected_bdd!(not_phi2, dd::bdd_not(phi2_bdd.get()));
    protected_bdd!(s_question, dd::bdd_and(phi1_bdd.get(), not_phi2.get()));

    if k == 0 || s_question.get() == dd::bdd_zero() {
        return s_yes_add.get();
    }

    protected_bdd!(
        m_question,
        dd::bdd_and(s_question.get(), mdp.get_valid_choices())
    );
    protected_add!(
        t_question,
        build_restricted_question_matrix(
            mdp,
            phi2_bdd.get(),
            s_question.get(),
            m_question.get(),
            config,
        )
    );

    protected_add!(res_add, s_yes_add.get());
    protected_add!(renamed);
    protected_add!(vals);
    protected_add!(stepped);

    let nd_var_set = mdp.nd_var_set();
    let nd_var_count = mdp.nd_variable_count();

    for i in 1..=k {
        trace!("MDP bounded-until iteration {}/{}", i, k);
        renamed.replace(dd::add_compose_with_map(
            res_add.get(),
            mdp.state.curr_to_next_map(),
        ));
        vals.replace(dd::add_matrix_multiply(
            t_question.get(),
            renamed.get(),
            mdp.state.next_var_set(),
        ));
        stepped.replace(resolve_nd_choice(
            vals.get(),
            m_question.get(),
            s_question.get(),
            nd_var_set,
            nd_var_count,
            dir,
        ));
        res_add.set(dd::add_plus(stepped.get(), s_yes_add.get()));
    }

    res_add.get()
}

/// `Prob0A`: states where the probability of `phi1 U phi2` is 0 under ALL adversaries
/// (`S_no` for `Pmax`).
fn prob0_a(mdp: &SymbolicMDP, phi1: BddNode, phi2: BddNode, config: CheckConfig) -> BddNode {
    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(s_curr_care, dd::bdd_and(phi1, not_phi2.get()));
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(mdp.get_reachable_bdd(), not_phi2.get());
    }

    // Project out A once: Exists a. Exists s'. (T_01 & R(s')) == Exists s'. ((Exists a. T_01) & R(s')).
    protected_bdd!(
        r_01,
        dd::bdd_exists_abstract(mdp.get_transitions_01(), mdp.nd_var_set())
    );

    // Restrict R_01: `sol` is always a subset of `phi1 | phi2` (no next fix-up needed),
    // and `step` masks by `s_curr_care` (fixing up the current-state restrict).
    if config.use_restrict {
        protected_bdd!(phi1_or_phi2, dd::bdd_or(phi1, phi2));
        protected_bdd!(
            s_next_care,
            dd::bdd_swap_variables(phi1_or_phi2.get(), mdp.state.curr_to_next_map())
        );
        r_01.replace(dd::bdd_restrict(r_01.get(), s_next_care.get()));
        r_01.replace(dd::bdd_restrict(r_01.get(), s_curr_care.get()));
    }

    protected_bdd!(sol, phi2);
    protected_bdd!(sol_next);
    protected_bdd!(pre);
    protected_bdd!(step);
    protected_bdd!(sol_prime);
    let mut iterations = 0usize;

    loop {
        iterations += 1;
        sol_next.replace(dd::bdd_compose_with_map(
            sol.get(),
            mdp.state.curr_to_next_map(),
        ));
        pre.replace(dd::bdd_and_then_existsabs(
            r_01.get(),
            sol_next.get(),
            mdp.state.next_var_set(),
        ));
        step.replace(dd::bdd_and(s_curr_care.get(), pre.get()));
        sol_prime.replace(dd::bdd_or(sol.get(), step.get()));

        if sol_prime.get() == sol.get() {
            sol.set(sol_prime.get());
            break;
        }
        sol.set(sol_prime.get());
    }

    trace!("prob0_a converged in {} iterations", iterations);

    protected_bdd!(not_sol, dd::bdd_not(sol.get()));
    dd::bdd_and(mdp.get_reachable_bdd(), not_sol.get())
}

/// `Prob0E`: states where there EXISTS an adversary with probability 0 of `phi1 U phi2`
/// (`S_no` for `Pmin`).
fn prob0_e(mdp: &SymbolicMDP, phi1: BddNode, phi2: BddNode, config: CheckConfig) -> BddNode {
    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(s_curr_care, dd::bdd_and(phi1, not_phi2.get()));
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(mdp.get_reachable_bdd(), not_phi2.get());
    }

    // Restrict `valid_choices` to `s_curr_care` and `trans_01` to `(phi1 | phi2)'` and
    // `m_care = s_curr_care & valid_choices`:
    // - `sol` is always a subset of `phi1 | phi2`, so `s_next_care` needs no fix-up.
    // - `has_bad` only inspects `good_choices` where `m_restricted(s, a)` holds, and
    //   `step = s_curr_care & !has_bad` masks out `s not in s_curr_care`.
    protected_bdd!(m_restricted, mdp.get_valid_choices());
    protected_bdd!(t01_restricted, mdp.get_transitions_01());
    if config.use_restrict {
        protected_bdd!(phi1_or_phi2, dd::bdd_or(phi1, phi2));
        protected_bdd!(
            s_next_care,
            dd::bdd_swap_variables(phi1_or_phi2.get(), mdp.state.curr_to_next_map())
        );
        protected_bdd!(
            m_care,
            dd::bdd_and(s_curr_care.get(), mdp.get_valid_choices())
        );
        m_restricted.replace(dd::bdd_restrict(m_restricted.get(), s_curr_care.get()));
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_next_care.get()));
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), m_care.get()));
    }

    protected_bdd!(sol, phi2);
    protected_bdd!(sol_next);
    protected_bdd!(good_choices);
    protected_bdd!(not_good_choices);
    protected_bdd!(has_bad);
    protected_bdd!(all_good);
    protected_bdd!(step);
    protected_bdd!(sol_prime);
    let mut iterations = 0usize;

    loop {
        iterations += 1;
        sol_next.replace(dd::bdd_compose_with_map(
            sol.get(),
            mdp.state.curr_to_next_map(),
        ));
        // Choices (s, a) with at least one successor in `sol`.
        good_choices.replace(dd::bdd_and_then_existsabs(
            t01_restricted.get(),
            sol_next.get(),
            mdp.state.next_var_set(),
        ));
        not_good_choices.replace(dd::bdd_not(good_choices.get()));
        // States with at least one valid choice that cannot reach `sol`:
        // Forall a. (M => G) == !(Exists a. (M & !G)).
        has_bad.replace(dd::bdd_and_then_existsabs(
            m_restricted.get(),
            not_good_choices.get(),
            mdp.nd_var_set(),
        ));
        all_good.replace(dd::bdd_not(has_bad.get()));

        step.replace(dd::bdd_and(s_curr_care.get(), all_good.get()));
        sol_prime.replace(dd::bdd_or(sol.get(), step.get()));

        if sol_prime.get() == sol.get() {
            sol.set(sol_prime.get());
            break;
        }
        sol.set(sol_prime.get());
    }

    trace!("prob0_e converged in {} iterations", iterations);

    protected_bdd!(not_sol, dd::bdd_not(sol.get()));
    dd::bdd_and(mdp.get_reachable_bdd(), not_sol.get())
}

/// `Prob1A`: states where probability of `phi1 U phi2` is 1 under ALL adversaries
/// (`S_yes` for `Pmin`), given `s_no = prob0_e(phi1, phi2)`.
fn prob1_a(
    mdp: &SymbolicMDP,
    phi1: BddNode,
    phi2: BddNode,
    s_no: BddNode,
    config: CheckConfig,
) -> BddNode {
    if s_no == dd::bdd_zero() {
        return mdp.get_reachable_bdd();
    }

    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(phi1_and_not_phi2, dd::bdd_and(phi1, not_phi2.get()));
    protected_bdd!(not_s_no, dd::bdd_not(s_no));
    protected_bdd!(
        s_curr_care,
        dd::bdd_and(phi1_and_not_phi2.get(), not_s_no.get())
    );
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(mdp.get_reachable_bdd(), not_s_no.get());
    }

    protected_bdd!(
        r_01,
        dd::bdd_exists_abstract(mdp.get_transitions_01(), mdp.nd_var_set())
    );

    // `sol` is always a subset of `s_no | s_curr_care`, and `step` masks by `s_curr_care`.
    if config.use_restrict {
        protected_bdd!(sol_domain, dd::bdd_or(s_no, s_curr_care.get()));
        protected_bdd!(
            s_next_care,
            dd::bdd_swap_variables(sol_domain.get(), mdp.state.curr_to_next_map())
        );
        r_01.replace(dd::bdd_restrict(r_01.get(), s_next_care.get()));
        r_01.replace(dd::bdd_restrict(r_01.get(), s_curr_care.get()));
    }

    protected_bdd!(sol, s_no);
    protected_bdd!(sol_next);
    protected_bdd!(pre);
    protected_bdd!(step);
    protected_bdd!(sol_prime);
    let mut iterations = 0usize;

    loop {
        iterations += 1;
        sol_next.replace(dd::bdd_compose_with_map(
            sol.get(),
            mdp.state.curr_to_next_map(),
        ));
        pre.replace(dd::bdd_and_then_existsabs(
            r_01.get(),
            sol_next.get(),
            mdp.state.next_var_set(),
        ));
        step.replace(dd::bdd_and(s_curr_care.get(), pre.get()));
        sol_prime.replace(dd::bdd_or(sol.get(), step.get()));

        if sol_prime.get() == sol.get() {
            sol.set(sol_prime.get());
            break;
        }
        sol.set(sol_prime.get());
    }

    trace!("prob1_a converged in {} iterations", iterations);

    protected_bdd!(not_sol, dd::bdd_not(sol.get()));
    dd::bdd_and(mdp.get_reachable_bdd(), not_sol.get())
}

/// `Prob1E`: states where there EXISTS an adversary with probability 1 of `phi1 U phi2`
/// (`S_yes` for `Pmax`), computed via Parker's nested fixpoint given `s_no = prob0_a(phi1, phi2)`.
fn prob1_e(
    mdp: &SymbolicMDP,
    phi1: BddNode,
    phi2: BddNode,
    s_no: BddNode,
    config: CheckConfig,
) -> BddNode {
    let reachable = mdp.get_reachable_bdd();
    protected_bdd!(not_s_no, dd::bdd_not(s_no));
    protected_bdd!(u, dd::bdd_and(reachable, not_s_no.get()));

    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(phi1_not_phi2, dd::bdd_and(phi1, not_phi2.get()));
    protected_bdd!(outer_curr_care, dd::bdd_and(u.get(), phi1_not_phi2.get()));
    if outer_curr_care.get() == dd::bdd_zero() {
        return phi2;
    }

    // Pre-restrict outer `valid_choices` and `trans_01`:
    // - `not_u_reachable = reachable & !u` is false outside `reachable`, so restricting
    //   `trans_01` on `reachable_next` is exact.
    // - Every outer iteration only queries states in `active_curr <= outer_curr_care`
    //   and choices in `m_outer_care = outer_curr_care & valid_choices`.
    protected_bdd!(m_outer, mdp.get_valid_choices());
    protected_bdd!(t01_outer, mdp.get_transitions_01());
    if config.use_restrict {
        protected_bdd!(
            reachable_next,
            dd::bdd_swap_variables(reachable, mdp.state.curr_to_next_map())
        );
        protected_bdd!(
            m_outer_care,
            dd::bdd_and(outer_curr_care.get(), mdp.get_valid_choices())
        );
        m_outer.replace(dd::bdd_restrict(m_outer.get(), outer_curr_care.get()));
        t01_outer.replace(dd::bdd_restrict(t01_outer.get(), reachable_next.get()));
        t01_outer.replace(dd::bdd_restrict(t01_outer.get(), m_outer_care.get()));
    }

    protected_bdd!(not_u);
    protected_bdd!(not_u_reachable);
    protected_bdd!(not_u_next);
    protected_bdd!(unsafe_choices);
    protected_bdd!(not_unsafe);
    protected_bdd!(safe_choices);
    protected_bdd!(safe_trans_01);
    protected_bdd!(safe_r_01);
    protected_bdd!(active_curr);
    protected_bdd!(v_domain);
    protected_bdd!(v_next_care);
    protected_bdd!(v);
    protected_bdd!(v_next);
    protected_bdd!(pre);
    protected_bdd!(step);
    protected_bdd!(v_prime);

    let mut outer_iters = 0usize;
    let mut inner_iters_total = 0usize;

    loop {
        outer_iters += 1;

        active_curr.replace(dd::bdd_and(u.get(), phi1_not_phi2.get()));
        if active_curr.get() == dd::bdd_zero() {
            u.set(phi2);
            break;
        }

        // Safe choices (s, a): valid choices whose ALL reachable successors stay inside `u`.
        not_u.replace(dd::bdd_not(u.get()));
        not_u_reachable.replace(dd::bdd_and(reachable, not_u.get()));
        not_u_next.replace(dd::bdd_compose_with_map(
            not_u_reachable.get(),
            mdp.state.curr_to_next_map(),
        ));
        unsafe_choices.replace(dd::bdd_and_then_existsabs(
            t01_outer.get(),
            not_u_next.get(),
            mdp.state.next_var_set(),
        ));
        not_unsafe.replace(dd::bdd_not(unsafe_choices.get()));
        safe_choices.replace(dd::bdd_and(m_outer.get(), not_unsafe.get()));

        // Project out A once per outer iteration so the entire inner loop operates on (S, S'),
        // then restrict `safe_r_01` to `(phi2 | active_curr)'` and `active_curr`.
        safe_trans_01.replace(dd::bdd_and(t01_outer.get(), safe_choices.get()));
        safe_r_01.replace(dd::bdd_exists_abstract(
            safe_trans_01.get(),
            mdp.nd_var_set(),
        ));
        if config.use_restrict {
            v_domain.replace(dd::bdd_or(phi2, active_curr.get()));
            v_next_care.replace(dd::bdd_swap_variables(
                v_domain.get(),
                mdp.state.curr_to_next_map(),
            ));
            safe_r_01.replace(dd::bdd_restrict(safe_r_01.get(), v_next_care.get()));
            safe_r_01.replace(dd::bdd_restrict(safe_r_01.get(), active_curr.get()));
        }

        // Inner least fixpoint: states in `u` that can reach `phi2` using only safe choices.
        v.replace(phi2);
        loop {
            inner_iters_total += 1;
            v_next.replace(dd::bdd_compose_with_map(
                v.get(),
                mdp.state.curr_to_next_map(),
            ));
            pre.replace(dd::bdd_and_then_existsabs(
                safe_r_01.get(),
                v_next.get(),
                mdp.state.next_var_set(),
            ));
            step.replace(dd::bdd_and(active_curr.get(), pre.get()));
            v_prime.replace(dd::bdd_or(v.get(), step.get()));

            if v_prime.get() == v.get() {
                v.set(v_prime.get());
                break;
            }
            v.set(v_prime.get());
        }

        if v.get() == u.get() {
            break;
        }
        u.set(v.get());
    }

    trace!(
        "prob1_e converged in {} outer iterations ({} inner iterations total)",
        outer_iters, inner_iters_total
    );

    u.get()
}

/// Verifies partition, boundary, and unrestricted Bellman residual invariants
/// for a computed MDP unbounded-until solution ADD.
fn verify_unbounded_until_solution(
    mdp: &SymbolicMDP,
    s_no: BddNode,
    s_yes: BddNode,
    s_question: BddNode,
    dir: OptDir,
    sol: AddNode,
    config: CheckConfig,
) {
    let reachable = mdp.get_reachable_bdd();
    let tol = INVARIANT_TOLERANCE_MULTIPLIER * config.epsilon;

    // 1. Partition invariants: S_no, S_yes, S_? are pairwise disjoint and cover Reachable.
    protected_bdd!(no_and_yes, dd::bdd_and(s_no, s_yes));
    assert_eq!(
        no_and_yes.get(),
        dd::bdd_zero(),
        "MDP {} S_no and S_yes must be disjoint",
        dir.label()
    );
    protected_bdd!(no_or_yes, dd::bdd_or(s_no, s_yes));
    protected_bdd!(known_and_q, dd::bdd_and(no_or_yes.get(), s_question));
    assert_eq!(
        known_and_q.get(),
        dd::bdd_zero(),
        "MDP {} S_? must be disjoint from S_no | S_yes",
        dir.label()
    );
    protected_bdd!(all_parts, dd::bdd_or(no_or_yes.get(), s_question));
    assert_eq!(
        all_parts.get(),
        reachable,
        "MDP {} S_no | S_yes | S_? must equal reachable states",
        dir.label()
    );

    // 2. Boundary invariants: sol == 0 on S_no and sol == 1 on S_yes.
    protected_add!(zero, dd::add_const(0.0));
    protected_add!(sol_no, dd::add_mask(sol, s_no));
    assert!(
        dd::add_equal_sup_norm(sol_no.get(), zero.get(), tol),
        "MDP {} unbounded-until solution must be 0.0 on S_no (tol={tol})",
        dir.label()
    );
    protected_add!(expected_yes, dd::bdd_to_add(s_yes));
    protected_add!(sol_yes, dd::add_mask(sol, s_yes));
    assert!(
        dd::add_equal_sup_norm(sol_yes.get(), expected_yes.get(), tol),
        "MDP {} unbounded-until solution must be 1.0 on S_yes (tol={tol})",
        dir.label()
    );

    // 3. Unrestricted Bellman residual on S_?:
    //    sol(s) == opt_{a in A(s)} sum_{s'} P(s, a, s') * sol(s') for every s in S_?.
    if s_question != dd::bdd_zero() {
        protected_bdd!(m_question, dd::bdd_and(s_question, mdp.get_valid_choices()));
        protected_add!(
            sol_next,
            dd::add_compose_with_map(sol, mdp.state.curr_to_next_map())
        );
        protected_add!(
            vals,
            dd::add_matrix_multiply(mdp.transitions(), sol_next.get(), mdp.state.next_var_set())
        );
        protected_add!(
            rhs_q,
            resolve_nd_choice(
                vals.get(),
                m_question.get(),
                s_question,
                mdp.nd_var_set(),
                mdp.nd_variable_count(),
                dir,
            )
        );
        protected_add!(sol_q, dd::add_mask(sol, s_question));
        assert!(
            dd::add_equal_sup_norm(sol_q.get(), rhs_q.get(), tol),
            "MDP {} unbounded-until Bellman residual exceeded tolerance {tol} on S_?",
            dir.label()
        );
    }
}

/// Runs symbolic MDP value iteration on `s_question` starting from `I_{s_yes}`.
fn solve_value_iteration(
    mdp: &SymbolicMDP,
    s_yes: BddNode,
    s_question: BddNode,
    dir: OptDir,
    config: CheckConfig,
) -> AddNode {
    protected_add!(s_yes_add, dd::bdd_to_add(s_yes));
    if s_question == dd::bdd_zero() {
        info!(
            "MDP {} resolved completely by precomputation (0 iterations)",
            dir.label()
        );
        return s_yes_add.get();
    }

    protected_bdd!(m_question, dd::bdd_and(s_question, mdp.get_valid_choices()));
    protected_add!(
        t_question,
        build_restricted_question_matrix(mdp, s_yes, s_question, m_question.get(), config)
    );

    protected_add!(sol, s_yes_add.get());
    protected_add!(sol_next);
    protected_add!(vals);
    protected_add!(step);
    protected_add!(sol_prime);

    let nd_var_set = mdp.nd_var_set();
    let nd_var_count = mdp.nd_variable_count();
    let mut iterations = 0usize;

    loop {
        iterations += 1;
        sol_next.replace(dd::add_compose_with_map(
            sol.get(),
            mdp.state.curr_to_next_map(),
        ));
        vals.replace(dd::add_matrix_multiply(
            t_question.get(),
            sol_next.get(),
            mdp.state.next_var_set(),
        ));
        step.replace(resolve_nd_choice(
            vals.get(),
            m_question.get(),
            s_question,
            nd_var_set,
            nd_var_count,
            dir,
        ));
        sol_prime.replace(dd::add_plus(step.get(), s_yes_add.get()));

        if dd::add_equal_sup_norm(sol.get(), sol_prime.get(), config.epsilon) {
            info!(
                "MDP {} value iteration converged in {} iterations",
                dir.label(),
                iterations
            );
            return sol_prime.get();
        }

        sol.set(sol_prime.get());
    }
}

/// Computes the probability ADD for `Popt=? [phi1 U phi2]`.
fn check_unbounded_until_probability_add(
    mdp: &mut SymbolicMDP,
    phi1: &Expr,
    phi2: &Expr,
    dir: OptDir,
    config: CheckConfig,
) -> AddNode {
    info!("Checking MDP {} unbounded until", dir.label());
    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut mdp.state, &mdp.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut mdp.state, &mdp.info, phi2)
    );

    protected_bdd!(s_no);
    protected_bdd!(s_yes);
    match dir {
        OptDir::Min => {
            s_no.replace(prob0_e(mdp, phi1_bdd.get(), phi2_bdd.get(), config));
            s_yes.replace(prob1_a(
                mdp,
                phi1_bdd.get(),
                phi2_bdd.get(),
                s_no.get(),
                config,
            ));
        }
        OptDir::Max => {
            s_no.replace(prob0_a(mdp, phi1_bdd.get(), phi2_bdd.get(), config));
            s_yes.replace(prob1_e(
                mdp,
                phi1_bdd.get(),
                phi2_bdd.get(),
                s_no.get(),
                config,
            ));
        }
    }

    protected_bdd!(no_or_yes, dd::bdd_or(s_no.get(), s_yes.get()));
    protected_bdd!(not_no_or_yes, dd::bdd_not(no_or_yes.get()));
    protected_bdd!(
        s_question,
        dd::bdd_and(mdp.get_reachable_bdd(), not_no_or_yes.get())
    );

    protected_add!(
        sol,
        solve_value_iteration(mdp, s_yes.get(), s_question.get(), dir, config)
    );
    if config.check_invariants {
        verify_unbounded_until_solution(
            mdp,
            s_no.get(),
            s_yes.get(),
            s_question.get(),
            dir,
            sol.get(),
            config,
        );
    }
    sol.get()
}

/// Computes the probability ADD for `Popt=? [phi1 R<=k phi2]` via `1 - P_{opt.flip()} [!phi1 U<=k !phi2]`.
fn check_bounded_release_probability_add(
    mdp: &mut SymbolicMDP,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    dir: OptDir,
    config: CheckConfig,
) -> AddNode {
    info!(
        "Checking MDP {} bounded release with bound k={}",
        dir.label(),
        k
    );
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        dual,
        check_bounded_until_probability_add(mdp, &not_phi1, &not_phi2, k, dir.flip(), config)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), dual.get())
}

/// Computes the probability ADD for `Popt=? [phi1 R phi2]` via `1 - P_{opt.flip()} [!phi1 U !phi2]`.
fn check_unbounded_release_probability_add(
    mdp: &mut SymbolicMDP,
    phi1: &Expr,
    phi2: &Expr,
    dir: OptDir,
    config: CheckConfig,
) -> AddNode {
    info!("Checking MDP {} unbounded release", dir.label());
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        dual,
        check_unbounded_until_probability_add(mdp, &not_phi1, &not_phi2, dir.flip(), config)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), dual.get())
}

/// Computes the probability ADD over current states for one MDP property using `config`.
///
/// Returns `Ok(None)` for unsupported property kinds (e.g., reward queries).
/// Callers must root the returned `AddNode` across subsequent Sylvan calls (e.g., `protected_add!`).
pub fn evaluate_mdp_property_add_with_config(
    mdp: &mut SymbolicMDP,
    property: &MDPProperty,
    config: CheckConfig,
) -> Result<Option<AddNode>> {
    let (dir, path) = match property {
        MDPProperty::MaxProbQuery(path) => (OptDir::Max, path),
        MDPProperty::MinProbQuery(path) => (OptDir::Min, path),
        MDPProperty::MaxRewardQuery(_) | MDPProperty::MinRewardQuery(_) => {
            return Ok(None);
        }
    };

    match path {
        PathFormula::Next(phi) => {
            info!("Checking MDP next property: {}", property);
            Ok(Some(check_next_probability_add(mdp, phi, dir)))
        }
        PathFormula::Until {
            lhs,
            rhs,
            bound: Some(k_expr),
        } => {
            let k = parse_non_negative_bound(k_expr, "Bounded-until")?;
            info!("Checking MDP bounded-until property: {}", property);
            Ok(Some(check_bounded_until_probability_add(
                mdp, lhs, rhs, k, dir, config,
            )))
        }
        PathFormula::Until {
            lhs,
            rhs,
            bound: None,
        } => {
            info!("Checking MDP unbounded-until property: {}", property);
            Ok(Some(check_unbounded_until_probability_add(
                mdp, lhs, rhs, dir, config,
            )))
        }
        PathFormula::Release {
            lhs,
            rhs,
            bound: Some(k_expr),
        } => {
            let k = parse_non_negative_bound(k_expr, "Bounded-release")?;
            info!("Checking MDP bounded-release property: {}", property);
            Ok(Some(check_bounded_release_probability_add(
                mdp, lhs, rhs, k, dir, config,
            )))
        }
        PathFormula::Release {
            lhs,
            rhs,
            bound: None,
        } => {
            info!("Checking MDP unbounded-release property: {}", property);
            Ok(Some(check_unbounded_release_probability_add(
                mdp, lhs, rhs, dir, config,
            )))
        }
    }
}

/// Evaluates one MDP property at the single initial state using `config`.
pub fn evaluate_mdp_property_at_initial_state_with_config(
    mdp: &mut SymbolicMDP,
    property: &MDPProperty,
    config: CheckConfig,
) -> Result<PropertyEvaluation> {
    let init = mdp.get_init_bdd();
    match evaluate_mdp_property_add_with_config(mdp, property, config)? {
        Some(probability_add_raw) => {
            protected_add!(probability_add, probability_add_raw);
            let value = evaluate_add_in_initial_state(&mdp.state, init, probability_add.get());
            debug!("Computed {} at initial state: {}", property, value);
            Ok(PropertyEvaluation::Probability(value))
        }
        None => Ok(PropertyEvaluation::Unsupported(
            "Reward properties are not supported yet",
        )),
    }
}

/// Evaluates one MDP property at the single initial state.
pub fn evaluate_mdp_property_at_initial_state(
    mdp: &mut SymbolicMDP,
    property: &MDPProperty,
) -> Result<PropertyEvaluation> {
    evaluate_mdp_property_at_initial_state_with_config(mdp, property, CheckConfig::default())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::analyze::analyse_mdp;
    use crate::constr_symbolic::build_symbolic_mdp;
    use crate::parser::{parse_mdp, parse_mdp_props};

    #[test]
    fn mdp_precomputations_restrict_equivalence() {
        let model_str =
            std::fs::read_to_string("tests/mdp/pctl_until.prism").expect("read pctl_until.prism");
        let prop_str =
            std::fs::read_to_string("tests/mdp/pctl_until.prop").expect("read pctl_until.prop");

        let mut ast = parse_mdp(&model_str).expect("parse MDP");
        let (mut prop_consts, mut props) = parse_mdp_props(&prop_str).expect("parse MDP props");
        ast.constants.append(&mut prop_consts);
        ast.properties.append(&mut props);
        let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analyse MDP");
        let mut mdp = build_symbolic_mdp(ast, info);

        let on = CheckConfig {
            use_restrict: true,
            check_invariants: true,
            parallel_lp: true,
            ..CheckConfig::default()
        };
        let off = CheckConfig {
            use_restrict: false,
            check_invariants: true,
            parallel_lp: true,
            ..CheckConfig::default()
        };

        let properties = mdp.ast.properties.clone();
        for prop in &properties {
            let path = match prop {
                MDPProperty::MaxProbQuery(p) | MDPProperty::MinProbQuery(p) => p,
                _ => continue,
            };
            let (phi1, phi2) = match path {
                PathFormula::Until {
                    lhs,
                    rhs,
                    bound: None,
                } => (lhs.as_ref().clone(), rhs.as_ref().clone()),
                PathFormula::Release {
                    lhs,
                    rhs,
                    bound: None,
                } => (negate_expr(lhs), negate_expr(rhs)),
                _ => continue,
            };

            protected_bdd!(
                phi1_bdd,
                state_formula_to_bdd(&mut mdp.state, &mdp.info, &phi1)
            );
            protected_bdd!(
                phi2_bdd,
                state_formula_to_bdd(&mut mdp.state, &mdp.info, &phi2)
            );

            // Check Prob0A / Prob1E (Pmax)
            protected_bdd!(s_no_a_on, prob0_a(&mdp, phi1_bdd.get(), phi2_bdd.get(), on));
            protected_bdd!(
                s_no_a_off,
                prob0_a(&mdp, phi1_bdd.get(), phi2_bdd.get(), off)
            );
            assert_eq!(
                s_no_a_on.get(),
                s_no_a_off.get(),
                "prob0_a BDD mismatch for {prop}"
            );

            protected_bdd!(
                s_yes_e_on,
                prob1_e(&mdp, phi1_bdd.get(), phi2_bdd.get(), s_no_a_on.get(), on)
            );
            protected_bdd!(
                s_yes_e_off,
                prob1_e(&mdp, phi1_bdd.get(), phi2_bdd.get(), s_no_a_off.get(), off)
            );
            assert_eq!(
                s_yes_e_on.get(),
                s_yes_e_off.get(),
                "prob1_e BDD mismatch for {prop}"
            );

            // Check Prob0E / Prob1A (Pmin)
            protected_bdd!(s_no_e_on, prob0_e(&mdp, phi1_bdd.get(), phi2_bdd.get(), on));
            protected_bdd!(
                s_no_e_off,
                prob0_e(&mdp, phi1_bdd.get(), phi2_bdd.get(), off)
            );
            assert_eq!(
                s_no_e_on.get(),
                s_no_e_off.get(),
                "prob0_e BDD mismatch for {prop}"
            );

            protected_bdd!(
                s_yes_a_on,
                prob1_a(&mdp, phi1_bdd.get(), phi2_bdd.get(), s_no_e_on.get(), on)
            );
            protected_bdd!(
                s_yes_a_off,
                prob1_a(&mdp, phi1_bdd.get(), phi2_bdd.get(), s_no_e_off.get(), off)
            );
            assert_eq!(
                s_yes_a_on.get(),
                s_yes_a_off.get(),
                "prob1_a BDD mismatch for {prop}"
            );
        }
    }
}
