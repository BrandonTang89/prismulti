use std::collections::HashMap;

use anyhow::Result;
use prismulti::analyze::{analyse_csg, analyse_dtmc, analyse_mdp};
use prismulti::ast::{CSGProperty, Coalition, MDPProperty, PathFormula, RewardFormula};
use prismulti::constr_symbolic::{build_symbolic_csg, build_symbolic_dtmc, build_symbolic_mdp};
use prismulti::dd_manager::{AddNode, BddNode, dd};
use prismulti::parser::{
    parse_csg, parse_csg_props, parse_dtmc, parse_dtmc_props, parse_mdp, parse_mdp_props,
};
use prismulti::sym_check::{
    CheckConfig, evaluate_csg_property_add_with_config, evaluate_mdp_property_add_with_config,
    evaluate_property_add_with_config,
};
use prismulti::symbolic_csg::SymbolicCSG;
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
        parallel_lp: true,
        ..CheckConfig::default()
    };
    let off = CheckConfig {
        use_restrict: false,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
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
        parallel_lp: true,
        ..CheckConfig::default()
    };
    let off = CheckConfig {
        use_restrict: false,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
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
        parallel_lp: true,
        ..CheckConfig::default()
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

fn build_csg(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) -> Result<SymbolicCSG> {
    let model_str = std::fs::read_to_string(model_path)?;
    let prop_str = std::fs::read_to_string(prop_path)?;

    let mut ast = parse_csg(&model_str)?;
    let (mut prop_constants, mut properties) = parse_csg_props(&prop_str)?;
    ast.constants.append(&mut prop_constants);
    ast.properties.append(&mut properties);

    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let info = analyse_csg(&mut ast, &const_overrides)?;
    Ok(build_symbolic_csg(ast, info))
}

fn assert_csg_restrict_and_parallel_equivalence(
    model_path: &str,
    prop_path: &str,
    consts: &[(&str, &str)],
) {
    let mut csg = build_csg(model_path, prop_path, consts)
        .unwrap_or_else(|e| panic!("Failed to build CSG {model_path}: {e}"));

    let default_cfg = CheckConfig {
        use_restrict: true,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
    };
    let no_restrict_cfg = CheckConfig {
        use_restrict: false,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
    };
    let seq_lp_cfg = CheckConfig {
        use_restrict: true,
        check_invariants: true,
        parallel_lp: false,
        ..CheckConfig::default()
    };

    let base_tol = ADD_EQUIV_TOL_MULTIPLIER * dd::epsilon();
    let reachable = csg.get_reachable_bdd();
    let props = csg.ast.properties.clone();

    for (idx, prop) in props.iter().enumerate() {
        let ctx = format!("{model_path} prop #{} ({prop})", idx + 1);
        let is_prob = matches!(
            prop,
            CSGProperty::MaxProbQuery { .. } | CSGProperty::MinProbQuery { .. }
        );
        let default_res = evaluate_csg_property_add_with_config(&mut csg, prop, default_cfg);
        let Some(raw_default) = (match default_res {
            Ok(opt) => opt,
            Err(e)
                if matches!(
                    prop,
                    CSGProperty::MaxRewardQuery {
                        formula: RewardFormula::Reachability(_),
                        ..
                    } | CSGProperty::MinRewardQuery {
                        formula: RewardFormula::Reachability(_),
                        ..
                    }
                ) && e.to_string().contains("non-negative") =>
            {
                // Verify all configs reject negative reachability rewards consistently.
                assert!(
                    evaluate_csg_property_add_with_config(&mut csg, prop, no_restrict_cfg).is_err(),
                    "{ctx}: restrict=off must also reject negative reachability rewards"
                );
                assert!(
                    evaluate_csg_property_add_with_config(&mut csg, prop, seq_lp_cfg).is_err(),
                    "{ctx}: parallel_lp=off must also reject negative reachability rewards"
                );
                continue;
            }
            Err(e) => panic!("{ctx} (default) failed: {e}"),
        }) else {
            continue;
        };
        protected_add!(add_default, raw_default);

        let raw_no_restrict =
            evaluate_csg_property_add_with_config(&mut csg, prop, no_restrict_cfg)
                .unwrap_or_else(|e| panic!("{ctx} (restrict=off) failed: {e}"))
                .expect("default returned Some so restrict=off must too");
        protected_add!(add_no_restrict, raw_no_restrict);

        let raw_seq_lp = evaluate_csg_property_add_with_config(&mut csg, prop, seq_lp_cfg)
            .unwrap_or_else(|e| panic!("{ctx} (parallel_lp=off) failed: {e}"))
            .expect("default returned Some so parallel_lp=off must too");
        protected_add!(add_seq_lp, raw_seq_lp);

        protected_add!(masked_default, dd::add_mask(add_default.get(), reachable));
        protected_add!(
            masked_no_restrict,
            dd::add_mask(add_no_restrict.get(), reachable)
        );
        protected_add!(masked_seq_lp, dd::add_mask(add_seq_lp.get(), reachable));

        let tol = if is_prob {
            base_tol
        } else {
            let stats = dd::add_leaf_stats(masked_default.get());
            let max_abs = stats.max.abs().max(stats.min.abs());
            let scale = if max_abs.is_finite() {
                max_abs.max(1.0)
            } else {
                1.0
            };
            base_tol * scale
        };

        assert!(
            dd::add_equal_sup_norm(masked_default.get(), masked_no_restrict.get(), tol),
            "{ctx}: CSG ADD mismatch between use_restrict=true and false (tol={tol})"
        );
        assert!(
            dd::add_equal_sup_norm(masked_default.get(), masked_seq_lp.get(), tol),
            "{ctx}: CSG ADD mismatch between parallel_lp=true and false (tol={tol})"
        );
        if is_prob {
            assert_probabilities_in_unit_interval(masked_default.get(), reachable, &ctx);
        }
    }
}

#[test]
fn csg_restrict_and_parallel_lp_full_add_equivalence() {
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/csg_three_player.prism",
        "tests/csg/csg_three_player.prop",
        &[],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/rps2.prism",
        "tests/csg/rps2.prop",
        &[("k", "3")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/csg_rock_paper_scissors.prism",
        "tests/csg/rps2.prop",
        &[("k", "4")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/rps2_rounds.prism",
        "tests/csg/rps2_rounds.prop",
        &[("k", "3")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/jamming4.prism",
        "tests/csg/jamming.prop",
        &[("slots", "2")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/ids_simple.prism",
        "tests/csg/ids.prop",
        &[("rounds", "4"), ("K", "3")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/robot_coordination2.prism",
        "tests/csg/robot_coordination2.prop",
        &[("l", "3"), ("q", "0.1"), ("k", "4")],
    );
    assert_csg_restrict_and_parallel_equivalence(
        "tests/csg/aloha_backoff2.prism",
        "tests/csg/aloha_backoff2.prop",
        &[("bcmax", "1"), ("D", "2"), ("q", "0.8")],
    );
}

#[test]
fn csg_zero_sum_duality_and_coalition_monotonicity() {
    let mut csg = build_csg("tests/csg/rps2.prism", "tests/csg/rps2.prop", &[("k", "1")])
        .expect("Failed to build rps2 CSG");
    let cfg = CheckConfig {
        use_restrict: true,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
    };
    let tol = ADD_EQUIV_TOL_MULTIPLIER * dd::epsilon();
    let reachable = csg.get_reachable_bdd();
    let props = csg.ast.properties.clone();

    for prop in &props {
        let path = match prop {
            CSGProperty::MaxProbQuery { path, .. } | CSGProperty::MinProbQuery { path, .. }
                if matches!(path, PathFormula::Until { .. } | PathFormula::Next(_)) =>
            {
                path.clone()
            }
            _ => continue,
        };

        // 1. Zero-sum duality: <<p1>> Pmin=? [psi] == <<p2>> Pmax=? [psi] across all reachable states.
        let p1_min = CSGProperty::MinProbQuery {
            coalition: Coalition::Resolved(vec![0]),
            path: path.clone(),
        };
        let p2_max = CSGProperty::MaxProbQuery {
            coalition: Coalition::Resolved(vec![1]),
            path: path.clone(),
        };
        protected_add!(
            p1_min_add,
            evaluate_csg_property_add_with_config(&mut csg, &p1_min, cfg)
                .expect("p1 min")
                .expect("ADD")
        );
        protected_add!(
            p2_max_add,
            evaluate_csg_property_add_with_config(&mut csg, &p2_max, cfg)
                .expect("p2 max")
                .expect("ADD")
        );
        protected_add!(m1, dd::add_mask(p1_min_add.get(), reachable));
        protected_add!(m2, dd::add_mask(p2_max_add.get(), reachable));
        assert!(
            dd::add_equal_sup_norm(m1.get(), m2.get(), tol),
            "Zero-sum duality violated on rps2 for {path}"
        );

        // 2. Coalition monotonicity: <<>> Pmax <= <<p1>> Pmax <= <<p1,p2>> Pmax on all reachable states.
        let empty_max = CSGProperty::MaxProbQuery {
            coalition: Coalition::Resolved(vec![]),
            path: path.clone(),
        };
        let p1_max = CSGProperty::MaxProbQuery {
            coalition: Coalition::Resolved(vec![0]),
            path: path.clone(),
        };
        let all_max = CSGProperty::MaxProbQuery {
            coalition: Coalition::Resolved(vec![0, 1]),
            path: path.clone(),
        };
        protected_add!(
            empty_add,
            evaluate_csg_property_add_with_config(&mut csg, &empty_max, cfg)
                .expect("empty max")
                .expect("ADD")
        );
        protected_add!(
            p1_add,
            evaluate_csg_property_add_with_config(&mut csg, &p1_max, cfg)
                .expect("p1 max")
                .expect("ADD")
        );
        protected_add!(
            all_add,
            evaluate_csg_property_add_with_config(&mut csg, &all_max, cfg)
                .expect("all max")
                .expect("ADD")
        );

        protected_bdd!(bad_low, dd::add_greater_than(empty_add.get(), p1_add.get()));
        protected_bdd!(bad_low_r, dd::bdd_and(reachable, bad_low.get()));
        assert_eq!(
            bad_low_r.get(),
            dd::bdd_zero(),
            "Coalition monotonicity <<>> <= <<p1>> violated for {path}"
        );

        protected_bdd!(bad_high, dd::add_greater_than(p1_add.get(), all_add.get()));
        protected_bdd!(bad_high_r, dd::bdd_and(reachable, bad_high.get()));
        assert_eq!(
            bad_high_r.get(),
            dd::bdd_zero(),
            "Coalition monotonicity <<p1>> <= <<*>> violated for {path}"
        );
    }
}

#[test]
fn csg_reward_zero_sum_duality_and_coalition_monotonicity() {
    type RewardCase = (
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    );
    let cases: &[RewardCase] = &[
        (
            "tests/csg/csg_rock_paper_scissors.prism",
            "tests/csg/rps2.prop",
            &[("k", "3")],
        ),
        (
            "tests/csg/ids_simple.prism",
            "tests/csg/ids.prop",
            &[("rounds", "4"), ("K", "3")],
        ),
    ];

    let cfg = CheckConfig {
        use_restrict: true,
        check_invariants: true,
        parallel_lp: true,
        ..CheckConfig::default()
    };

    for &(model_path, prop_path, consts) in cases {
        let mut csg = build_csg(model_path, prop_path, consts)
            .unwrap_or_else(|e| panic!("build {model_path}: {e}"));
        let reachable = csg.get_reachable_bdd();
        let props = csg.ast.properties.clone();

        for prop in &props {
            let (reward_struct, formula) = match prop {
                CSGProperty::MaxRewardQuery {
                    reward_struct,
                    formula,
                    ..
                }
                | CSGProperty::MinRewardQuery {
                    reward_struct,
                    formula,
                    ..
                } if !matches!(formula, RewardFormula::TotalCumulative) => {
                    (reward_struct.clone(), formula.clone())
                }
                _ => continue,
            };

            // 1. Zero-sum reward duality: <<p1>> Rmin == <<p2>> Rmax on all reachable states.
            let p1_min = CSGProperty::MinRewardQuery {
                coalition: Coalition::Resolved(vec![0]),
                reward_struct: reward_struct.clone(),
                formula: formula.clone(),
            };
            let p2_max = CSGProperty::MaxRewardQuery {
                coalition: Coalition::Resolved(vec![1]),
                reward_struct: reward_struct.clone(),
                formula: formula.clone(),
            };
            protected_add!(
                p1_min_add,
                evaluate_csg_property_add_with_config(&mut csg, &p1_min, cfg)
                    .expect("p1 Rmin")
                    .expect("ADD")
            );
            protected_add!(
                p2_max_add,
                evaluate_csg_property_add_with_config(&mut csg, &p2_max, cfg)
                    .expect("p2 Rmax")
                    .expect("ADD")
            );
            protected_add!(m1, dd::add_mask(p1_min_add.get(), reachable));
            protected_add!(m2, dd::add_mask(p2_max_add.get(), reachable));
            let stats = dd::add_leaf_stats(m1.get());
            let scale = if stats.max.is_finite() {
                stats.max.abs().max(1.0)
            } else {
                1.0
            };
            let tol = ADD_EQUIV_TOL_MULTIPLIER * dd::epsilon() * scale;
            assert!(
                dd::add_equal_sup_norm(m1.get(), m2.get(), tol),
                "CSG reward zero-sum duality violated on {model_path} for {formula}"
            );

            // 2. Coalition monotonicity: <<>> Rmax <= <<p1>> Rmax <= <<p1,p2>> Rmax.
            let empty_max = CSGProperty::MaxRewardQuery {
                coalition: Coalition::Resolved(vec![]),
                reward_struct: reward_struct.clone(),
                formula: formula.clone(),
            };
            let p1_max = CSGProperty::MaxRewardQuery {
                coalition: Coalition::Resolved(vec![0]),
                reward_struct: reward_struct.clone(),
                formula: formula.clone(),
            };
            let all_max = CSGProperty::MaxRewardQuery {
                coalition: Coalition::Resolved(vec![0, 1]),
                reward_struct: reward_struct.clone(),
                formula: formula.clone(),
            };
            protected_add!(
                empty_add,
                evaluate_csg_property_add_with_config(&mut csg, &empty_max, cfg)
                    .expect("empty Rmax")
                    .expect("ADD")
            );
            protected_add!(
                p1_add,
                evaluate_csg_property_add_with_config(&mut csg, &p1_max, cfg)
                    .expect("p1 Rmax")
                    .expect("ADD")
            );
            protected_add!(
                all_add,
                evaluate_csg_property_add_with_config(&mut csg, &all_max, cfg)
                    .expect("all Rmax")
                    .expect("ADD")
            );

            protected_add!(tol_add, dd::add_const(tol));
            protected_add!(p1_plus_tol, dd::add_plus(p1_add.get(), tol_add.get()));
            protected_bdd!(
                bad_low,
                dd::add_greater_than(empty_add.get(), p1_plus_tol.get())
            );
            protected_bdd!(bad_low_r, dd::bdd_and(reachable, bad_low.get()));
            assert_eq!(
                bad_low_r.get(),
                dd::bdd_zero(),
                "CSG reward monotonicity <<>> <= <<p1>> violated on {model_path} for {formula}"
            );

            protected_add!(all_plus_tol, dd::add_plus(all_add.get(), tol_add.get()));
            protected_bdd!(
                bad_high,
                dd::add_greater_than(p1_add.get(), all_plus_tol.get())
            );
            protected_bdd!(bad_high_r, dd::bdd_and(reachable, bad_high.get()));
            assert_eq!(
                bad_high_r.get(),
                dd::bdd_zero(),
                "CSG reward monotonicity <<p1>> <= <<*>> violated on {model_path} for {formula}"
            );
        }
    }
}
