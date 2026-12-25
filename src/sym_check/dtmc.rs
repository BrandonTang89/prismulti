//! Symbolic probabilistic model checking for supported DTMC path properties.

use anyhow::Result;
use tracing::{debug, info, trace};

use crate::ast::{DTMCProperty, Expr, PathFormula};
use crate::dd_manager::dd;
use crate::dd_manager::{AddNode, BddNode};
use crate::sym_check::{
    CheckConfig, INVARIANT_TOLERANCE_MULTIPLIER, PropertyEvaluation, evaluate_add_in_initial_state,
    negate_expr, parse_non_negative_bound, state_formula_to_bdd,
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
        dd::add_compose_with_map(phi_add.get(), dtmc.state.curr_to_next_map())
    );

    dd::add_matrix_multiply(
        dtmc.transitions(),
        phi_next.get(),
        dtmc.state.next_var_set(),
    )
}

/// Computes the probability ADD for `P=? [phi1 U<=k phi2]`.
fn check_bounded_until_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    config: CheckConfig,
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
        dd::add_times(s_question_add.get(), dtmc.transitions())
    );

    protected_add!(res_add, s_yes_add.get());
    protected_add!(renamed);
    protected_add!(stepped);

    // Restrict to minimise t_question size (see docs/dd_restrict.md):
    // - `res` is 0 outside `phi2 | s_question`, so restricting on `active_next` needs no fix-up.
    // - Restricting on `s_question` is fixed up via `add_mask(stepped, s_question)` below.
    if config.use_restrict {
        protected_bdd!(active_states, dd::bdd_or(phi2_bdd.get(), s_question.get()));
        protected_bdd!(
            active_next,
            dd::bdd_swap_variables(active_states.get(), dtmc.state.curr_to_next_map())
        );
        t_question.replace(dd::add_restrict(t_question.get(), active_next.get()));
        t_question.replace(dd::add_restrict(t_question.get(), s_question.get()));
    }

    for i in 1..=k {
        trace!("Bounded-until iteration {}/{}", i, k);
        renamed.replace(dd::add_compose_with_map(
            res_add.get(),
            dtmc.state.curr_to_next_map(),
        ));

        stepped.replace(dd::add_matrix_multiply(
            t_question.get(),
            renamed.get(),
            dtmc.state.next_var_set(),
        ));
        stepped.replace(dd::add_mask(stepped.get(), s_question.get()));

        res_add.set(dd::add_plus(stepped.get(), s_yes_add.get()));
    }
    res_add.get()
}

fn solve_jacobi(
    dtmc: &mut SymbolicDTMC,
    a: AddNode,
    b: AddNode,
    init: AddNode,
    config: CheckConfig,
) -> AddNode {
    let identity_bdd = dtmc.get_curr_next_identity_bdd();
    protected_add!(identity_add, dd::bdd_to_add(identity_bdd));

    protected_add!(a_diag, dd::add_times(a, identity_add.get()));

    protected_add!(ones, dd::add_const(1.0));
    protected_add!(
        d,
        dd::add_matrix_multiply(a_diag.get(), ones.get(), dtmc.state.next_var_set())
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
    if config.use_restrict {
        protected_bdd!(
            reachable_next,
            dd::bdd_swap_variables(reachable, dtmc.state.curr_to_next_map())
        );
        a_prime.replace(dd::add_restrict(a_prime.get(), reachable_next.get()));
        a_prime.replace(dd::add_restrict(a_prime.get(), reachable));
    }

    let mut iterations = 0usize;
    loop {
        iterations += 1;
        sol_next.replace(dd::add_compose_with_map(
            sol.get(),
            dtmc.state.curr_to_next_map(),
        ));

        matmul.replace(dd::add_matrix_multiply(
            a_prime.get(),
            sol_next.get(),
            dtmc.state.next_var_set(),
        ));

        matmul.replace(dd::add_mask(matmul.get(), reachable));

        sol_prime.replace(dd::add_plus(matmul.get(), b_prime.get()));

        if dd::add_equal_sup_norm(sol.get(), sol_prime.get(), config.epsilon) {
            info!("Jacobi converged in {} iterations", iterations);
            return sol_prime.get();
        }

        sol.set(sol_prime.get());
    }
}

fn prob0(dtmc: &SymbolicDTMC, phi1: BddNode, phi2: BddNode, config: CheckConfig) -> BddNode {
    protected_bdd!(not_phi2, dd::bdd_not(phi2));
    protected_bdd!(s_curr_care, dd::bdd_and(phi1, not_phi2.get()));
    if s_curr_care.get() == dd::bdd_zero() {
        return dd::bdd_and(dtmc.get_reachable_bdd(), not_phi2.get());
    }

    // Restrict T_01 on `(phi1 | phi2)'` (no fix-up needed) and `s_curr_care` (fixed up by `step`).
    protected_bdd!(t01_restricted, dtmc.get_transitions_01());
    if config.use_restrict {
        protected_bdd!(phi1_or_phi2, dd::bdd_or(phi1, phi2));
        protected_bdd!(
            s_next_care,
            dd::bdd_swap_variables(phi1_or_phi2.get(), dtmc.state.curr_to_next_map())
        );
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_next_care.get()));
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_curr_care.get()));
    }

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
            dtmc.state.curr_to_next_map(),
        ));

        post.replace(dd::bdd_and_then_existsabs(
            t01_restricted.get(),
            sol_next.get(),
            dtmc.state.next_var_set(),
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

fn prob1(
    dtmc: &SymbolicDTMC,
    phi1: BddNode,
    phi2: BddNode,
    s_no: BddNode,
    config: CheckConfig,
) -> BddNode {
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
    protected_bdd!(t01_restricted, dtmc.get_transitions_01());
    if config.use_restrict {
        protected_bdd!(sol_domain, dd::bdd_or(s_no, s_curr_care.get()));
        protected_bdd!(
            s_next_care,
            dd::bdd_swap_variables(sol_domain.get(), dtmc.state.curr_to_next_map())
        );
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_next_care.get()));
        t01_restricted.replace(dd::bdd_restrict(t01_restricted.get(), s_curr_care.get()));
    }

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
            dtmc.state.curr_to_next_map(),
        ));

        post.replace(dd::bdd_and_then_existsabs(
            t01_restricted.get(),
            sol_next.get(),
            dtmc.state.next_var_set(),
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

/// Verifies partition, boundary, and unrestricted linear-system / Bellman residual
/// invariants for a computed DTMC unbounded-until solution ADD.
fn verify_unbounded_until_solution(
    dtmc: &SymbolicDTMC,
    s_no: BddNode,
    s_yes: BddNode,
    s_question: BddNode,
    sol: AddNode,
    config: CheckConfig,
) {
    let reachable = dtmc.get_reachable_bdd();
    let tol = INVARIANT_TOLERANCE_MULTIPLIER * config.epsilon;

    // 1. Partition invariants: S_no, S_yes, S_? are pairwise disjoint and cover Reachable.
    protected_bdd!(no_and_yes, dd::bdd_and(s_no, s_yes));
    assert_eq!(
        no_and_yes.get(),
        dd::bdd_zero(),
        "DTMC S_no and S_yes must be disjoint"
    );
    protected_bdd!(no_or_yes, dd::bdd_or(s_no, s_yes));
    protected_bdd!(known_and_q, dd::bdd_and(no_or_yes.get(), s_question));
    assert_eq!(
        known_and_q.get(),
        dd::bdd_zero(),
        "DTMC S_? must be disjoint from S_no | S_yes"
    );
    protected_bdd!(all_parts, dd::bdd_or(no_or_yes.get(), s_question));
    assert_eq!(
        all_parts.get(),
        reachable,
        "DTMC S_no | S_yes | S_? must equal reachable states"
    );

    // 2. Boundary invariants: sol == 0 on S_no and sol == 1 on S_yes.
    protected_add!(zero, dd::add_const(0.0));
    protected_add!(sol_no, dd::add_mask(sol, s_no));
    assert!(
        dd::add_equal_sup_norm(sol_no.get(), zero.get(), tol),
        "DTMC unbounded-until solution must be 0.0 on S_no (tol={tol})"
    );
    protected_add!(expected_yes, dd::bdd_to_add(s_yes));
    protected_add!(sol_yes, dd::add_mask(sol, s_yes));
    assert!(
        dd::add_equal_sup_norm(sol_yes.get(), expected_yes.get(), tol),
        "DTMC unbounded-until solution must be 1.0 on S_yes (tol={tol})"
    );

    // 3. Unrestricted Bellman / linear-system residual on S_?:
    //    sol(s) == sum_{s'} P(s, s') * sol(s') for every s in S_?.
    if s_question != dd::bdd_zero() {
        protected_add!(
            sol_next,
            dd::add_compose_with_map(sol, dtmc.state.curr_to_next_map())
        );
        protected_add!(
            rhs,
            dd::add_matrix_multiply(
                dtmc.transitions(),
                sol_next.get(),
                dtmc.state.next_var_set()
            )
        );
        protected_add!(rhs_q, dd::add_mask(rhs.get(), s_question));
        protected_add!(sol_q, dd::add_mask(sol, s_question));
        assert!(
            dd::add_equal_sup_norm(sol_q.get(), rhs_q.get(), tol),
            "DTMC unbounded-until Bellman residual exceeded tolerance {tol} on S_?"
        );
    }
}

fn check_unbounded_until_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    config: CheckConfig,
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

    protected_bdd!(s_no, prob0(dtmc, phi1_bdd.get(), phi2_bdd.get(), config));
    protected_bdd!(
        s_yes,
        prob1(dtmc, phi1_bdd.get(), phi2_bdd.get(), s_no.get(), config)
    );

    protected_bdd!(no_or_yes, dd::bdd_or(s_no.get(), s_yes.get()));
    protected_bdd!(not_no_or_yes, dd::bdd_not(no_or_yes.get()));

    protected_bdd!(
        s_question,
        dd::bdd_and(dtmc.get_reachable_bdd(), not_no_or_yes.get())
    );

    protected_add!(b, dd::bdd_to_add(s_yes.get()));
    if s_question.get() == dd::bdd_zero() {
        if config.check_invariants {
            verify_unbounded_until_solution(
                dtmc,
                s_no.get(),
                s_yes.get(),
                s_question.get(),
                b.get(),
                config,
            );
        }
        return b.get();
    }

    protected_add!(s_question_add, dd::bdd_to_add(s_question.get()));

    protected_add!(
        t_question,
        dd::add_times(dtmc.transitions(), s_question_add.get())
    );

    let identity_bdd = dtmc.get_curr_next_identity_bdd();
    protected_add!(identity_add, dd::bdd_to_add(identity_bdd));

    protected_add!(a, dd::add_minus(identity_add.get(), t_question.get()));

    protected_add!(sol, solve_jacobi(dtmc, a.get(), b.get(), b.get(), config));
    if config.check_invariants {
        verify_unbounded_until_solution(
            dtmc,
            s_no.get(),
            s_yes.get(),
            s_question.get(),
            sol.get(),
            config,
        );
    }
    sol.get()
}

/// Computes the probability ADD for `P=? [phi1 R<=k phi2]`.
fn check_bounded_release_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    k: u32,
    config: CheckConfig,
) -> AddNode {
    info!("Checking bounded release with bound k={}", k);
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        tmp,
        check_bounded_until_probability_add(dtmc, &not_phi1, &not_phi2, k, config)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), tmp.get())
}

/// Computes the probability ADD for `P=? [phi1 R phi2]`.
fn check_unbounded_release_probability_add(
    dtmc: &mut SymbolicDTMC,
    phi1: &Expr,
    phi2: &Expr,
    config: CheckConfig,
) -> AddNode {
    info!("Checking unbounded release");
    let not_phi1 = negate_expr(phi1);
    let not_phi2 = negate_expr(phi2);

    protected_add!(
        tmp,
        check_unbounded_until_probability_add(dtmc, &not_phi1, &not_phi2, config)
    );
    protected_add!(one, dd::add_const(1.0));
    dd::add_minus(one.get(), tmp.get())
}

/// Computes the probability ADD over current states for one DTMC property using `config`.
///
/// Returns `Ok(None)` for unsupported property kinds (e.g., reward queries).
/// Callers must root the returned `AddNode` across subsequent Sylvan calls (e.g., `protected_add!`).
pub fn evaluate_property_add_with_config(
    dtmc: &mut SymbolicDTMC,
    property: &DTMCProperty,
    config: CheckConfig,
) -> Result<Option<AddNode>> {
    match property {
        DTMCProperty::ProbQuery(PathFormula::Next(phi)) => {
            info!("Checking probability next property: {}", property);
            Ok(Some(check_next_probability_add(dtmc, phi)))
        }
        DTMCProperty::ProbQuery(PathFormula::Until {
            lhs,
            rhs,
            bound: Some(k_expr),
        }) => {
            let k = parse_non_negative_bound(k_expr, "Bounded-until")?;
            info!("Checking bounded-until property: {}", property);
            Ok(Some(check_bounded_until_probability_add(
                dtmc, lhs, rhs, k, config,
            )))
        }
        DTMCProperty::ProbQuery(PathFormula::Until {
            lhs,
            rhs,
            bound: None,
        }) => {
            info!("Checking unbounded-until property: {}", property);
            Ok(Some(check_unbounded_until_probability_add(
                dtmc, lhs, rhs, config,
            )))
        }
        DTMCProperty::ProbQuery(PathFormula::Release {
            lhs,
            rhs,
            bound: Some(k_expr),
        }) => {
            let k = parse_non_negative_bound(k_expr, "Bounded-release")?;
            info!("Checking bounded-release property: {}", property);
            Ok(Some(check_bounded_release_probability_add(
                dtmc, lhs, rhs, k, config,
            )))
        }
        DTMCProperty::ProbQuery(PathFormula::Release {
            lhs,
            rhs,
            bound: None,
        }) => {
            info!("Checking unbounded-release property: {}", property);
            Ok(Some(check_unbounded_release_probability_add(
                dtmc, lhs, rhs, config,
            )))
        }
        DTMCProperty::RewardQuery(_) => Ok(None),
    }
}

/// Evaluates one DTMC property at the single initial state using `config`.
pub fn evaluate_property_at_initial_state_with_config(
    dtmc: &mut SymbolicDTMC,
    property: &DTMCProperty,
    config: CheckConfig,
) -> Result<PropertyEvaluation> {
    let init = dtmc.get_init_bdd();
    match evaluate_property_add_with_config(dtmc, property, config)? {
        Some(probability_add_raw) => {
            protected_add!(probability_add, probability_add_raw);
            let value = evaluate_add_in_initial_state(&dtmc.state, init, probability_add.get());
            debug!("Computed {} value at initial state: {}", property, value);
            Ok(PropertyEvaluation::Probability(value))
        }
        None => Ok(PropertyEvaluation::Unsupported(
            "Reward properties are not supported yet",
        )),
    }
}

/// Evaluates one DTMC property at the single initial state.
pub fn evaluate_property_at_initial_state(
    dtmc: &mut SymbolicDTMC,
    property: &DTMCProperty,
) -> Result<PropertyEvaluation> {
    evaluate_property_at_initial_state_with_config(dtmc, property, CheckConfig::default())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::analyze::analyse_dtmc;
    use crate::constr_symbolic::build_symbolic_dtmc;
    use crate::parser::{parse_dtmc, parse_dtmc_props};

    #[test]
    fn dtmc_prob0_and_prob1_restrict_equivalence() {
        let model_str =
            std::fs::read_to_string("tests/dtmc/pctl_until.prism").expect("read pctl_until.prism");
        let prop_str =
            std::fs::read_to_string("tests/dtmc/pctl_until.prop").expect("read pctl_until.prop");

        let mut ast = parse_dtmc(&model_str).expect("parse DTMC");
        let (mut prop_consts, mut props) = parse_dtmc_props(&prop_str).expect("parse DTMC props");
        ast.constants.append(&mut prop_consts);
        ast.properties.append(&mut props);
        let info = analyse_dtmc(&mut ast, &HashMap::new()).expect("analyse DTMC");
        let mut dtmc = build_symbolic_dtmc(ast, info);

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

        let properties = dtmc.ast.properties.clone();
        for prop in &properties {
            let (phi1, phi2) = match prop {
                DTMCProperty::ProbQuery(PathFormula::Until {
                    lhs,
                    rhs,
                    bound: None,
                }) => (lhs.as_ref().clone(), rhs.as_ref().clone()),
                DTMCProperty::ProbQuery(PathFormula::Release {
                    lhs,
                    rhs,
                    bound: None,
                }) => (negate_expr(lhs), negate_expr(rhs)),
                _ => continue,
            };

            protected_bdd!(
                phi1_bdd,
                state_formula_to_bdd(&mut dtmc.state, &dtmc.info, &phi1)
            );
            protected_bdd!(
                phi2_bdd,
                state_formula_to_bdd(&mut dtmc.state, &dtmc.info, &phi2)
            );

            protected_bdd!(s_no_on, prob0(&dtmc, phi1_bdd.get(), phi2_bdd.get(), on));
            protected_bdd!(s_no_off, prob0(&dtmc, phi1_bdd.get(), phi2_bdd.get(), off));
            assert_eq!(
                s_no_on.get(),
                s_no_off.get(),
                "prob0 BDD mismatch for {prop}"
            );

            protected_bdd!(
                s_yes_on,
                prob1(&dtmc, phi1_bdd.get(), phi2_bdd.get(), s_no_on.get(), on)
            );
            protected_bdd!(
                s_yes_off,
                prob1(&dtmc, phi1_bdd.get(), phi2_bdd.get(), s_no_off.get(), off)
            );
            assert_eq!(
                s_yes_on.get(),
                s_yes_off.get(),
                "prob1 BDD mismatch for {prop}"
            );
        }
    }
}
