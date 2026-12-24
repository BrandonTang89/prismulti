//! Symbolic probabilistic model checking for supported DTMC path properties.

use anyhow::Result;
use tracing::{debug, info, trace};

use crate::ast::{DTMCProperty, Expr, PathFormula};
use crate::dd_manager::dd;
use crate::dd_manager::{AddNode, BddNode};
use crate::sym_check::{
    PropertyEvaluation, evaluate_add_in_initial_state, negate_expr, parse_non_negative_bound,
    state_formula_to_bdd,
};
use crate::symbolic_dtmc::SymbolicDTMC;
use crate::{protected_add, protected_bdd};

/// Computes the probability ADD for `P=? [X phi]`.
fn check_next_probability_add(dtmc: &mut SymbolicDTMC, phi: &Expr) -> AddNode {
    protected_bdd!(
        phi_bdd,
        state_formula_to_bdd(&mut dtmc.state, &dtmc.info, phi)
    );
    protected_add!(phi_add, dd::bdd_to_add(phi_bdd.get()));

    protected_add!(
        phi_next,
        dd::add_compose_with_map(phi_add.get(), dtmc.state.curr_to_next_map.get())
    );

    dd::add_matrix_multiply(
        dtmc.transitions.get(),
        phi_next.get(),
        dtmc.state.next_var_set.get(),
    )
}

/// Computes the probability ADD for `P=? [phi1 U<=k phi2]`.
fn check_bounded_until_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
) -> AddNode {
    info!("Checking bounded until with bound k={}", k);

    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut dtmc.state, &dtmc.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut dtmc.state, &dtmc.info, phi2)
    );

    protected_add!(s_yes_add, dd::bdd_to_add(phi2_bdd.get()));

    protected_bdd!(not_phi2, dd::bdd_not(phi2_bdd.get()));
    protected_bdd!(
        phi1_and_not_phi2,
        dd::bdd_and(phi1_bdd.get(), not_phi2.get())
    );

    let reachable = dtmc.get_reachable_bdd();
    protected_bdd!(s_question, dd::bdd_and(reachable, phi1_and_not_phi2.get()));
    if k == 0 || s_question.get() == dd::bdd_zero() {
        return s_yes_add.get();
    }

    protected_add!(s_question_add, dd::bdd_to_add(s_question.get()));

    protected_add!(
        t_question,
        dd::add_times(s_question_add.get(), dtmc.transitions.get())
    );

    protected_add!(res_add, s_yes_add.get());
    protected_add!(renamed);
    protected_add!(stepped);

    // Restrict to minimise t_question size (see docs/dd_restrict.md):
    // - `res` is 0 outside `phi2 | s_question`, so restricting on `active_next` needs no fix-up.
    // - Restricting on `s_question` is fixed up via `add_mask(stepped, s_question)` below.
    protected_bdd!(active_states, dd::bdd_or(phi2_bdd.get(), s_question.get()));
    protected_bdd!(
        active_next,
        dd::bdd_swap_variables(active_states.get(), dtmc.state.curr_to_next_map.get())
    );
    t_question.replace(dd::add_restrict(t_question.get(), active_next.get()));
    t_question.replace(dd::add_restrict(t_question.get(), s_question.get()));

    for i in 1..=k {
        trace!("Bounded-until iteration {}/{}", i, k);
        renamed.replace(dd::add_compose_with_map(
            res_add.get(),
            dtmc.state.curr_to_next_map.get(),
        ));

        stepped.replace(dd::add_matrix_multiply(
            t_question.get(),
            renamed.get(),
            dtmc.state.next_var_set.get(),
        ));
        stepped.replace(dd::add_mask(stepped.get(), s_question.get()));

        res_add.set(dd::add_plus(stepped.get(), s_yes_add.get()));
    }
    res_add.get()
}

fn solve_jacobi(dtmc: &mut SymbolicDTMC, a: AddNode, b: AddNode, init: AddNode) -> AddNode {
    let identity_bdd = dtmc.get_curr_next_identity_bdd();
    protected_add!(identity_add, dd::bdd_to_add(identity_bdd));

    protected_add!(a_diag, dd::add_times(a, identity_add.get()));

    protected_add!(ones, dd::add_const(1.0));
    protected_add!(
        d,
        dd::add_matrix_multiply(a_diag.get(), ones.get(), dtmc.state.next_var_set.get())
    );

    protected_add!(
        d,
        dd::add_max_abstract(d.get(), dtmc.state.next_var_set.get())
    );

    protected_add!(neg_one, dd::add_const(-1.0));
    protected_add!(a_neg, dd::add_times(a, neg_one.get()));

    protected_bdd!(not_identity_bdd, dd::bdd_not(identity_bdd));
    protected_add!(not_identity_add, dd::bdd_to_add(not_identity_bdd.get()));
    protected_add!(
        a_off_diag,
        dd::add_times(a_neg.get(), not_identity_add.get())
    );

    protected_add!(a_prime, dd::add_divide(a_off_diag.get(), d.get()));
    protected_add!(b_prime, dd::add_divide(b, d.get()));
    protected_add!(sol, init);

    protected_add!(sol_next);
    protected_add!(matmul);
    protected_add!(sol_prime);

    let reachable = dtmc.get_reachable_bdd();

    // Restrict to minimise a_prime size.
    protected_bdd!(
        reachable_next,
        dd::bdd_swap_variables(reachable, dtmc.state.curr_to_next_map.get())
    );
    a_prime.replace(dd::add_restrict(a_prime.get(), reachable_next.get()));
    a_prime.replace(dd::add_restrict(a_prime.get(), reachable));

    let mut iterations = 0usize;
    loop {
        iterations += 1;
        sol_next.replace(dd::add_compose_with_map(
            sol.get(),
            dtmc.state.curr_to_next_map.get(),
        ));

        matmul.replace(dd::add_matrix_multiply(
            a_prime.get(),
            sol_next.get(),
            dtmc.state.next_var_set.get(),
        ));

        matmul.replace(dd::add_mask(matmul.get(), reachable));

        sol_prime.replace(dd::add_plus(matmul.get(), b_prime.get()));

        if dd::add_equal_sup_norm(sol.get(), sol_prime.get(), dd::epsilon()) {
            info!("Jacobi converged in {} iterations", iterations);
            return sol_prime.get();
        }

        sol.set(sol_prime.get());
    }
}

fn prob0(dtmc: &SymbolicDTMC, phi1: BddNode, phi2: BddNode) -> BddNode {
    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(s_curr_care, dd::bdd_and(phi1, not_phi2.get()));
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(dtmc.get_reachable_bdd(), not_phi2.get());
    }

    // Restrict T_01 on `(phi1 | phi2)'` (no fix-up needed) and `s_curr_care` (fixed up by `step`).
    protected_bdd!(phi1_or_phi2, dd::bdd_or(phi1, phi2));
    protected_bdd!(
        s_next_care,
        dd::bdd_swap_variables(phi1_or_phi2.get(), dtmc.state.curr_to_next_map.get())
    );
    protected_bdd!(
        t01_restricted,
        dd::bdd_restrict(dtmc.get_transitions_01(), s_next_care.get())
    );
    t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_curr_care.get()));

    protected_bdd!(sol, phi2);
    protected_bdd!(sol_next);
    protected_bdd!(post);
    protected_bdd!(step);
    protected_bdd!(sol_prime);
    let mut iterations = 0usize;

    loop {
        iterations += 1;

        sol_next.replace(dd::bdd_compose_with_map(
            sol.get(),
            dtmc.state.curr_to_next_map.get(),
        ));

        post.replace(dd::bdd_and_then_existsabs(
            t01_restricted.get(),
            sol_next.get(),
            dtmc.state.next_var_set.get(),
        ));

        step.replace(dd::bdd_and(s_curr_care.get(), post.get()));

        sol_prime.replace(dd::bdd_or(sol.get(), step.get()));

        if sol_prime.get() == sol.get() {
            sol.set(sol_prime.get());
            break;
        }
        sol.set(sol_prime.get());
    }

    trace!("prob0 converged in {} iterations", iterations);

    let reachable = dtmc.get_reachable_bdd();
    protected_bdd!(not_sol, dd::bdd_not(sol.get()));
    dd::bdd_and(reachable, not_sol.get())
}

fn prob1(dtmc: &SymbolicDTMC, phi1: BddNode, phi2: BddNode, s_no: BddNode) -> BddNode {
    if s_no == dd::bdd_zero() {
        return dtmc.get_reachable_bdd();
    }

    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(phi1_and_not_phi2, dd::bdd_and(phi1, not_phi2.get()));
    protected_bdd!(not_s_no, dd::bdd_not(s_no));
    protected_bdd!(
        s_curr_care,
        dd::bdd_and(phi1_and_not_phi2.get(), not_s_no.get())
    );
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(dtmc.get_reachable_bdd(), not_s_no.get());
    }

    // Restrict T_01 on `(s_no | s_curr_care)'` and `s_curr_care`.
    protected_bdd!(sol_domain, dd::bdd_or(s_no, s_curr_care.get()));
    protected_bdd!(
        s_next_care,
        dd::bdd_swap_variables(sol_domain.get(), dtmc.state.curr_to_next_map.get())
    );
    protected_bdd!(
        t01_restricted,
        dd::bdd_restrict(dtmc.get_transitions_01(), s_next_care.get())
    );
    t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_curr_care.get()));

    protected_bdd!(sol, s_no);
    protected_bdd!(sol_next);
    protected_bdd!(post);
    protected_bdd!(step);
    protected_bdd!(sol_prime);
    let mut iterations = 0usize;

    loop {
        iterations += 1;

        sol_next.replace(dd::bdd_compose_with_map(
            sol.get(),
            dtmc.state.curr_to_next_map.get(),
        ));

        post.replace(dd::bdd_and_then_existsabs(
            t01_restricted.get(),
            sol_next.get(),
            dtmc.state.next_var_set.get(),
        ));

        step.replace(dd::bdd_and(s_curr_care.get(), post.get()));

        sol_prime.replace(dd::bdd_or(sol.get(), step.get()));

        if sol_prime.get() == sol.get() {
            sol.set(sol_prime.get());
            break;
        }
        sol.set(sol_prime.get());
    }

    trace!("prob1 converged in {} iterations", iterations);

    protected_bdd!(not_sol, dd::bdd_not(sol.get()));
    dd::bdd_and(dtmc.get_reachable_bdd(), not_sol.get())
}

fn check_unbounded_until_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
) -> AddNode {
    info!("Checking unbounded until");
    protected_bdd!(
        phi1_bdd,
        state_formula_to_bdd(&mut dtmc.state, &dtmc.info, phi1)
    );
    protected_bdd!(
        phi2_bdd,
        state_formula_to_bdd(&mut dtmc.state, &dtmc.info, phi2)
    );

    protected_bdd!(s_no, prob0(dtmc, phi1_bdd.get(), phi2_bdd.get()));
    protected_bdd!(
        s_yes,
        prob1(dtmc, phi1_bdd.get(), phi2_bdd.get(), s_no.get())
    );

    protected_bdd!(no_or_yes, dd::bdd_or(s_no.get(), s_yes.get()));
    protected_bdd!(not_no_or_yes, dd::bdd_not(no_or_yes.get()));

    protected_bdd!(
        s_question,
        dd::bdd_and(dtmc.get_reachable_bdd(), not_no_or_yes.get())
    );

    protected_add!(b, dd::bdd_to_add(s_yes.get()));
    if s_question.get() == dd::bdd_zero() {
        return b.get();
    }

    protected_add!(s_question_add, dd::bdd_to_add(s_question.get()));

    protected_add!(
        t_question,
        dd::add_times(dtmc.transitions.get(), s_question_add.get())
    );

    let identity_bdd = dtmc.get_curr_next_identity_bdd();
    protected_add!(identity_add, dd::bdd_to_add(identity_bdd));

    protected_add!(a, dd::add_minus(identity_add.get(), t_question.get()));

    solve_jacobi(dtmc, a.get(), b.get(), b.get())
}

/// Computes the probability ADD for `P=? [phi1 R<=k phi2]`.
fn check_bounded_release_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
) -> AddNode {
    info!("Checking bounded release with bound k={}", k);
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        tmp,
        check_bounded_until_probability_add(dtmc, &not_phi1, &not_phi2, k)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), tmp.get())
}

/// Computes the probability ADD for `P=? [phi1 R phi2]`.
fn check_unbounded_release_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
) -> AddNode {
    info!("Checking unbounded release");
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        tmp,
        check_unbounded_until_probability_add(dtmc, &not_phi1, &not_phi2)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), tmp.get())
}

/// Evaluates one DTMC property at the single initial state.
pub fn evaluate_property_at_initial_state(
    dtmc: &mut SymbolicDTMC,
    property: &DTMCProperty,
) -> Result<PropertyEvaluation> {
    let init = dtmc.get_init_bdd();
    match property {
        DTMCProperty::ProbQuery(PathFormula::Next(phi)) => {
            info!("Checking probability next property: {}", property);
            protected_add!(probability_add, check_next_probability_add(dtmc, phi));
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!("Computed P=? [X phi] value at initial state: {}", value);
            Ok(PropertyEvaluation::Probability(value))
        }
        DTMCProperty::ProbQuery(PathFormula::Until {
            lhs,
            rhs,
            bound: Some(k_expr),
        }) => {
            let k = parse_non_negative_bound(k_expr, "Bounded-until")?;
            info!("Checking bounded-until property: {}", property);
            protected_add!(
                probability_add,
                check_bounded_until_probability_add(dtmc, lhs, rhs, k)
            );
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!(
                "Computed P=? [phi1 U<=k phi2] value at initial state: {}",
                value
            );
            Ok(PropertyEvaluation::Probability(value))
        }
        DTMCProperty::ProbQuery(PathFormula::Until {
            lhs,
            rhs,
            bound: None,
        }) => {
            info!("Checking unbounded-until property: {}", property);
            protected_add!(
                probability_add,
                check_unbounded_until_probability_add(dtmc, lhs, rhs)
            );
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!(
                "Computed P=? [phi1 U phi2] value at initial state: {}",
                value
            );
            Ok(PropertyEvaluation::Probability(value))
        }
        DTMCProperty::ProbQuery(PathFormula::Release {
            lhs,
            rhs,
            bound: Some(k_expr),
        }) => {
            let k = parse_non_negative_bound(k_expr, "Bounded-release")?;
            info!("Checking bounded-release property: {}", property);
            protected_add!(
                probability_add,
                check_bounded_release_probability_add(dtmc, lhs, rhs, k)
            );
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!(
                "Computed P=? [phi1 R<=k phi2] value at initial state: {}",
                value
            );
            Ok(PropertyEvaluation::Probability(value))
        }
        DTMCProperty::ProbQuery(PathFormula::Release {
            lhs,
            rhs,
            bound: None,
        }) => {
            info!("Checking unbounded-release property: {}", property);
            protected_add!(
                probability_add,
                check_unbounded_release_probability_add(dtmc, lhs, rhs)
            );
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!(
                "Computed P=? [phi1 R phi2] value at initial state: {}",
                value
            );
            Ok(PropertyEvaluation::Probability(value))
        }
        DTMCProperty::RewardQuery(_) => Ok(PropertyEvaluation::Unsupported(
            "Reward properties are not supported yet",
        )),
    }
}
