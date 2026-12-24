use std::collections::HashMap;

use anyhow::Result;
use prismulti::analyze::{analyse_dtmc, analyse_mdp};
use prismulti::ast::{MDPProperty, PathFormula};
use prismulti::constr_symbolic::{build_symbolic_dtmc, build_symbolic_mdp};
use prismulti::dd_manager::{AddNode, BddNode, dd};
use prismulti::parser::{parse_dtmc, parse_dtmc_props, parse_mdp, parse_mdp_props};
use prismulti::sym_check::{
    CheckConfig, evaluate_mdp_property_add_with_config, evaluate_property_add_with_config,
};
use prismulti::symbolic_dtmc::SymbolicDTMC;
use prismulti::symbolic_mdp::SymbolicMDP;
use prismulti::{protected_add, protected_bdd};

const ADD_EQUIV_TOL_MULTIPLIER: f64 = 10.0;

fn build_dtmc(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) -> Result<SymbolicDTMC> {
    let model_str = std::fs::read_to_string(model_path)?;
    let prop_str = std::fs::read_to_string(prop_path)?;

    let mut ast = parse_dtmc(&model_str)?;
    let (mut prop_constants, mut properties) = parse_dtmc_props(&prop_str)?;
    ast.constants.append(&mut prop_constants);
    ast.properties.append(&mut properties);

    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let info = analyse_dtmc(&mut ast, &const_overrides)?;
    Ok(build_symbolic_dtmc(ast, info))
}

fn build_mdp(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) -> Result<SymbolicMDP> {
    let model_str = std::fs::read_to_string(model_path)?;
    let prop_str = std::fs::read_to_string(prop_path)?;

    let mut ast = parse_mdp(&model_str)?;
    let (mut prop_constants, mut properties) = parse_mdp_props(&prop_str)?;
    ast.constants.append(&mut prop_constants);
    ast.properties.append(&mut properties);

    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let info = analyse_mdp(&mut ast, &const_overrides)?;
    Ok(build_symbolic_mdp(ast, info))
}

/// Asserts that `values` lies within `[0 - eps, 1 + eps]` on every state in `reachable`.
fn assert_probabilities_in_unit_interval(values: AddNode, reachable: BddNode, context: &str) {
    protected_add!(zero, dd::add_const(0.0));
    protected_add!(one, dd::add_const(1.0));

    protected_bdd!(below_zero, dd::add_less_than(values, zero.get()));
    protected_bdd!(bad_low, dd::bdd_and(reachable, below_zero.get()));
    assert_eq!(
        bad_low.get(),
        dd::bdd_zero(),
        "{context}: found reachable state with probability < 0"
    );

    protected_bdd!(above_one, dd::add_greater_than(values, one.get()));
    protected_bdd!(bad_high, dd::bdd_and(reachable, above_one.get()));
    assert_eq!(
        bad_high.get(),
        dd::bdd_zero(),
        "{context}: found reachable state with probability > 1"
    );
}

fn assert_dtmc_restrict_equivalence(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) {
    let mut dtmc = build_dtmc(model_path, prop_path, consts)
        .unwrap_or_else(|e| panic!("Failed to build DTMC {model_path}: {e}"));

    let on = CheckConfig {
        use_restrict: true,
        check_invariants: true,
    };
    let off = CheckConfig {
        use_restrict: false,
        check_invariants: true,
    };
    let tol = ADD_EQUIV_TOL_MULTIPLIER * dd::epsilon();
    let reachable = dtmc.get_reachable_bdd();
    let props = dtmc.ast.properties.clone();

    for (idx, prop) in props.iter().enumerate() {
        let ctx = format!("{model_path} prop #{} ({prop})", idx + 1);
        let Some(raw_on) = evaluate_property_add_with_config(&mut dtmc, prop, on)
            .unwrap_or_else(|e| panic!("{ctx} (restrict=on) failed: {e}"))
        else {
            continue;
        };
        protected_add!(add_on, raw_on);

        let raw_off = evaluate_property_add_with_config(&mut dtmc, prop, off)
            .unwrap_or_else(|e| panic!("{ctx} (restrict=off) failed: {e}"))
            .expect("restrict=on returned Some so restrict=off must too");
        protected_add!(add_off, raw_off);

        protected_add!(masked_on, dd::add_mask(add_on.get(), reachable));
        protected_add!(masked_off, dd::add_mask(add_off.get(), reachable));

        assert!(
            dd::add_equal_sup_norm(masked_on.get(), masked_off.get(), tol),
            "{ctx}: probability ADD mismatch between use_restrict=true and use_restrict=false (tol={tol})"
        );
        assert_probabilities_in_unit_interval(masked_on.get(), reachable, &ctx);
    }
}

fn assert_mdp_restrict_equivalence(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) {
    let mut mdp = build_mdp(model_path, prop_path, consts)
        .unwrap_or_else(|e| panic!("Failed to build MDP {model_path}: {e}"));

    let on = CheckConfig {
        use_restrict: true,
        check_invariants: true,
    };
    let off = CheckConfig {
        use_restrict: false,
        check_invariants: true,
    };
    let tol = ADD_EQUIV_TOL_MULTIPLIER * dd::epsilon();
    let reachable = mdp.get_reachable_bdd();
    let props = mdp.ast.properties.clone();

    for (idx, prop) in props.iter().enumerate() {
        let ctx = format!("{model_path} prop #{} ({prop})", idx + 1);
        let Some(raw_on) = evaluate_mdp_property_add_with_config(&mut mdp, prop, on)
            .unwrap_or_else(|e| panic!("{ctx} (restrict=on) failed: {e}"))
        else {
            continue;
        };
        protected_add!(add_on, raw_on);

        let raw_off = evaluate_mdp_property_add_with_config(&mut mdp, prop, off)
            .unwrap_or_else(|e| panic!("{ctx} (restrict=off) failed: {e}"))
            .expect("restrict=on returned Some so restrict=off must too");
        protected_add!(add_off, raw_off);

        protected_add!(masked_on, dd::add_mask(add_on.get(), reachable));
        protected_add!(masked_off, dd::add_mask(add_off.get(), reachable));

        assert!(
            dd::add_equal_sup_norm(masked_on.get(), masked_off.get(), tol),
            "{ctx}: probability ADD mismatch between use_restrict=true and use_restrict=false (tol={tol})"
        );
        assert_probabilities_in_unit_interval(masked_on.get(), reachable, &ctx);
    }
}

#[test]
fn dtmc_restrict_on_off_full_add_equivalence() {
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/knuth_die.prism",
        "tests/dtmc/knuth_die.prop",
        &[("x", "4")],
    );
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/pctl_until.prism",
        "tests/dtmc/pctl_until.prop",
        &[],
    );
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/bounded_reach_1.prism",
        "tests/dtmc/bounded_reach_1.prop",
        &[],
    );
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/bounded_reach_2.prism",
        "tests/dtmc/bounded_reach_2.prop",
        &[],
    );
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/simple2_dtmc.prism",
        "tests/dtmc/simple2_dtmc.prop",
        &[],
    );
    assert_dtmc_restrict_equivalence(
        "tests/dtmc/brp.prism",
        "tests/dtmc/brp.prop",
        &[("N", "4"), ("MAX", "2")],
    );
}

#[test]
fn mdp_restrict_on_off_full_add_equivalence() {
    assert_mdp_restrict_equivalence(
        "tests/mdp/simple_mdp.prism",
        "tests/mdp/simple_mdp.prop",
        &[],
    );
    assert_mdp_restrict_equivalence(
        "tests/mdp/pctl_until.prism",
        "tests/mdp/pctl_until.prop",
        &[],
    );
    assert_mdp_restrict_equivalence("tests/mdp/robot.prism", "tests/mdp/robot.prop", &[]);
    assert_mdp_restrict_equivalence(
        "tests/mdp/safety_fig9.prism",
        "tests/mdp/safety_fig9.prop",
        &[],
    );
    assert_mdp_restrict_equivalence(
        "tests/mdp/mdp_lp_precomp.prism",
        "tests/mdp/mdp_lp_precomp.prop",
        &[],
    );
    assert_mdp_restrict_equivalence(
        "tests/mdp/mdp_ii_accuracy.prism",
        "tests/mdp/mdp_ii_accuracy.prop",
        &[],
    );
    assert_mdp_restrict_equivalence(
        "tests/mdp/consensus_coin2.prism",
        "tests/mdp/consensus_coin.prop",
        &[("K", "1"), ("k", "5")],
    );
}

#[test]
fn mdp_pmin_le_pmax_on_all_reachable_states() {
    let mut mdp = build_mdp(
        "tests/mdp/pctl_until.prism",
        "tests/mdp/pctl_until.prop",
        &[],
    )
    .expect("Failed to build pctl_until MDP");

    let cfg = CheckConfig {
        use_restrict: true,
        check_invariants: true,
    };
    let reachable = mdp.get_reachable_bdd();
    let props = mdp.ast.properties.clone();

    let mut path_formulas: Vec<PathFormula> = Vec::new();
    for prop in &props {
        if let MDPProperty::MaxProbQuery(path) | MDPProperty::MinProbQuery(path) = prop {
            path_formulas.push(path.clone());
        }
    }
    assert!(!path_formulas.is_empty());

    for path in &path_formulas {
        let min_prop = MDPProperty::MinProbQuery(path.clone());
        let max_prop = MDPProperty::MaxProbQuery(path.clone());

        protected_add!(
            min_add,
            evaluate_mdp_property_add_with_config(&mut mdp, &min_prop, cfg)
                .expect("Pmin failed")
                .expect("Pmin must produce ADD")
        );
        protected_add!(
            max_add,
            evaluate_mdp_property_add_with_config(&mut mdp, &max_prop, cfg)
                .expect("Pmax failed")
                .expect("Pmax must produce ADD")
        );

        // `add_greater_than(min, max)` checks `min - max > EPS`.
        protected_bdd!(
            violating,
            dd::add_greater_than(min_add.get(), max_add.get())
        );
        protected_bdd!(reachable_violating, dd::bdd_and(reachable, violating.get()));
        assert_eq!(
            reachable_violating.get(),
            dd::bdd_zero(),
            "Found reachable state where Pmin > Pmax for {path}"
        );
    }
}
