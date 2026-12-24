use std::collections::HashMap;

use anyhow::Result;
use prismulti::analyze::analyse_mdp;
use prismulti::ast::{Expr, MDPProperty, PathFormula};
use prismulti::constr_symbolic::build_symbolic_mdp;
use prismulti::parser::{parse_mdp, parse_mdp_props};
use prismulti::sym_check::{PropertyEvaluation, evaluate_mdp_property_at_initial_state};
use prismulti::symbolic_mdp::SymbolicMDP;

fn construct_symbolic_mdp_with_props(
    model_path: &str,
    prop_path: &str,
    consts: &[(&str, &str)],
) -> Result<SymbolicMDP> {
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

fn assert_close(actual: f64, expected: f64, eps: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= eps,
        "{context}: expected {expected}, got {actual} (eps={eps})"
    );
}

fn eval_prob(mdp: &mut SymbolicMDP, prop: &MDPProperty) -> f64 {
    match evaluate_mdp_property_at_initial_state(mdp, prop).expect("MDP property checking failed") {
        PropertyEvaluation::Probability(v) => v,
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got: {reason}"),
    }
}

#[test]
fn mdp_simple_mdp_all_33_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/simple_mdp.prism",
        "tests/mdp/simple_mdp.prop",
        &[],
    )
    .expect("Failed to construct simple_mdp");

    let expected = [
        0.1, 0.1, // F<=1, true U<=1
        0.2, 0.2, // F<=2, true U<=2
        0.4, 0.4, // F<=4, true U<=4
        0.0, 0.0, 0.0, 0.1, // Pmin F<=1,2,4,6
        0.9, 1.0, // Pmin/Pmax G<=1
        0.8, 1.0, // Pmin/Pmax G<=2
        0.7, 1.0, // Pmin/Pmax G<=3
        0.6, 1.0, // Pmin/Pmax G<=4
        0.5, 1.0, // Pmin/Pmax G<=5
        0.5, 1.0, // Pmin/Pmax G<6
        0.0, 1.0, // Pmin G<=6, Pmax G<=5
        0.9, // Pmax G<=7
        0.3, // Pmax [ s<=2 U t=1 ]
        0.1, 0.2, 0.3, 0.3, 0.3, 0.3, // Pmax [ s<=2 U<=1..6 t=1 ]
        0.3, // Pmax [ (s<=2 & t!=1) U t=1 ]
    ];

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), expected.len());

    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut mdp, prop);
        assert_close(
            actual,
            exp,
            1e-9,
            &format!("simple_mdp prop #{} ({prop})", idx + 1),
        );
    }
}

#[test]
fn mdp_robot_next_and_reachability_properties() {
    let mut mdp =
        construct_symbolic_mdp_with_props("tests/mdp/robot.prism", "tests/mdp/robot.prop", &[])
            .expect("Failed to construct robot MDP");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 1);
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        0.5,
        1e-9,
        "robot Pmax F goal1",
    );

    // Also test Pmin F s=5 (0.0) and Pmax/Pmin X (s=1) (0.6 vs 0.1).
    let s_eq_5 = Box::new(Expr::BinOp {
        lhs: Box::new(Expr::Ident("s".into())),
        op: prismulti::ast::BinOp::Eq,
        rhs: Box::new(Expr::IntLit(5)),
    });
    let s_eq_1 = Box::new(Expr::BinOp {
        lhs: Box::new(Expr::Ident("s".into())),
        op: prismulti::ast::BinOp::Eq,
        rhs: Box::new(Expr::IntLit(1)),
    });

    let pmin_goal = MDPProperty::MinProbQuery(PathFormula::Until {
        lhs: Box::new(Expr::BoolLit(true)),
        rhs: s_eq_5,
        bound: None,
    });
    assert_close(
        eval_prob(&mut mdp, &pmin_goal),
        0.0,
        1e-10,
        "robot Pmin F s=5",
    );

    let pmax_next = MDPProperty::MaxProbQuery(PathFormula::Next(s_eq_1.clone()));
    let pmin_next = MDPProperty::MinProbQuery(PathFormula::Next(s_eq_1));
    assert_close(
        eval_prob(&mut mdp, &pmax_next),
        0.6,
        1e-10,
        "robot Pmax X s=1",
    );
    assert_close(
        eval_prob(&mut mdp, &pmin_next),
        0.1,
        1e-10,
        "robot Pmin X s=1",
    );
}

#[test]
fn mdp_pctl_until_all_8_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/pctl_until.prism",
        "tests/mdp/pctl_until.prop",
        &[],
    )
    .expect("Failed to construct pctl_until MDP");

    let expected = [0.6, 0.2, 0.0, 0.0, 0.0, 0.6, 0.2, 0.0];
    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), expected.len());

    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut mdp, prop);
        assert_close(
            actual,
            exp,
            1e-10,
            &format!("pctl_until prop #{} ({prop})", idx + 1),
        );
    }
}

#[test]
fn mdp_lp_precomp_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/mdp_lp_precomp.prism",
        "tests/mdp/mdp_lp_precomp.prop",
        &[],
    )
    .expect("Failed to construct mdp_lp_precomp");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 2);
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        0.0,
        1e-10,
        "mdp_lp_precomp Pmin",
    );
    assert_close(
        eval_prob(&mut mdp, &props[1]),
        1.0,
        1e-10,
        "mdp_lp_precomp Pmax",
    );
}

#[test]
fn mdp_ii_accuracy_end_component() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/mdp_ii_accuracy.prism",
        "tests/mdp/mdp_ii_accuracy.prop",
        &[],
    )
    .expect("Failed to construct mdp_ii_accuracy");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 1);
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        10.0 / 11.0,
        1e-9,
        "mdp_ii_accuracy Pmax F s=1",
    );
}

#[test]
fn mdp_safety_fig9_sync_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/safety_fig9.prism",
        "tests/mdp/safety_fig9.prop",
        &[],
    )
    .expect("Failed to construct safety_fig9");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 2);
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        0.2,
        1e-10,
        "safety_fig9 Pmax F acc",
    );
    assert_close(
        eval_prob(&mut mdp, &props[1]),
        0.8,
        1e-10,
        "safety_fig9 Pmin G !acc",
    );
}

#[test]
fn mdp_tier2_leader_async3_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/leader_async3.prism",
        "tests/mdp/leader_async.prop",
        &[("K", "20")],
    )
    .expect("Failed to construct leader_async3");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 3);
    // Eventually a leader is elected with probability 1 under all adversaries.
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        1.0,
        1e-10,
        "leader_async3 Pmin F elected",
    );

    let pmin_k = eval_prob(&mut mdp, &props[1]);
    let pmax_k = eval_prob(&mut mdp, &props[2]);
    assert!(
        (0.0..=1.0).contains(&pmin_k) && (0.0..=1.0).contains(&pmax_k) && pmin_k <= pmax_k,
        "expected 0 <= Pmin ({pmin_k}) <= Pmax ({pmax_k}) <= 1"
    );
    assert!(
        pmax_k > 0.0,
        "expected leader election reachable within 20 steps"
    );
}

#[test]
fn mdp_tier2_firewire_abst_liveness() {
    let mut fw = construct_symbolic_mdp_with_props(
        "tests/mdp/firewire_abst.prism",
        "tests/mdp/firewire_abst.prop",
        &[("delay", "3"), ("fast", "0.5")],
    )
    .expect("Failed to construct firewire_abst");
    let fw_props = fw.ast.properties.clone();
    assert_close(
        eval_prob(&mut fw, &fw_props[0]),
        1.0,
        1e-10,
        "firewire_abst Pmin F s=9",
    );
}

#[test]
fn mdp_tier2_phil_nofair3_properties() {
    let mut phil = construct_symbolic_mdp_with_props(
        "tests/mdp/phil_nofair3.prism",
        "tests/mdp/phil_nofair.prop",
        &[("K", "10")],
    )
    .expect("Failed to construct phil_nofair3");
    let phil_props = phil.ast.properties.clone();
    assert_close(
        eval_prob(&mut phil, &phil_props[0]),
        1.0,
        1e-10,
        "phil_nofair3 Pmin F eat",
    );
    assert_close(
        eval_prob(&mut phil, &phil_props[1]),
        1.0,
        1e-10,
        "phil_nofair3 Pmax F eat",
    );
    assert_close(
        eval_prob(&mut phil, &phil_props[2]),
        0.0,
        1e-10,
        "phil_nofair3 Pmin F<=10 eat",
    );
    assert_close(
        eval_prob(&mut phil, &phil_props[3]),
        1.0,
        1e-10,
        "phil_nofair3 Pmax F<=10 eat",
    );
}

#[test]
fn mdp_tier2_consensus_coin2_properties() {
    let mut mdp = construct_symbolic_mdp_with_props(
        "tests/mdp/consensus_coin2.prism",
        "tests/mdp/consensus_coin.prop",
        &[("K", "2"), ("k", "10")],
    )
    .expect("Failed to construct consensus_coin2");

    let props = mdp.ast.properties.clone();
    assert_eq!(props.len(), 6);

    // C1: Pmin=? [ F "finished" ] == 1.0
    assert_close(eval_prob(&mut mdp, &props[0]), 1.0, 1e-10, "coin2 C1");

    // C2: Exact PRISM values for N=2, K=2 are 49/128 = 0.3828125 (symmetric).
    let pmin_all0 = eval_prob(&mut mdp, &props[1]);
    let pmin_all1 = eval_prob(&mut mdp, &props[2]);
    assert_close(pmin_all0, 49.0 / 128.0, 1e-8, "coin2 C2 all_coins_equal_0");
    assert_close(pmin_all1, 49.0 / 128.0, 1e-8, "coin2 C2 all_coins_equal_1");

    // Max probability of disagreeing at termination: exact 13/120.
    let pmax_disagree = eval_prob(&mut mdp, &props[3]);
    assert_close(pmax_disagree, 13.0 / 120.0, 1e-8, "coin2 Pmax disagree");

    // Bounded finish probabilities within k=10 steps.
    let pmin_k = eval_prob(&mut mdp, &props[4]);
    let pmax_k = eval_prob(&mut mdp, &props[5]);
    assert!(
        (0.0..=1.0).contains(&pmin_k) && (0.0..=1.0).contains(&pmax_k) && pmin_k <= pmax_k,
        "coin2 bounded finish: expected 0 <= {pmin_k} <= {pmax_k} <= 1"
    );
}

#[test]
fn mdp_edge_cases_zero_nd_bits_k0_and_unsupported_reward() {
    let model = r#"
mdp

module m
    s : [0..1] init 0;
    [] s=0 -> 0.25 : (s'=0) + 0.75 : (s'=1);
endmodule
"#;
    let props_str = r#"
Pmax=? [ X (s=1) ]
Pmin=? [ X (s=1) ]
Pmax=? [ true U<=0 (s=1) ]
Pmin=? [ true U<=0 (s=0) ]
Pmax=? [ F (s=1) ]
Pmin=? [ F (s=1) ]
Pmax=? [ G (s=0) ]
Rmax=? [ F (s=1) ]
"#;

    let mut ast = parse_mdp(model).expect("parse model");
    let (_, mut props) = parse_mdp_props(props_str).expect("parse props");
    ast.properties.append(&mut props);
    let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analyse");
    let mut mdp = build_symbolic_mdp(ast, info);
    assert_eq!(mdp.nd_variable_count(), 0);

    let props = mdp.ast.properties.clone();
    assert_close(
        eval_prob(&mut mdp, &props[0]),
        0.75,
        1e-10,
        "zero-nd Pmax X",
    );
    assert_close(
        eval_prob(&mut mdp, &props[1]),
        0.75,
        1e-10,
        "zero-nd Pmin X",
    );
    assert_close(
        eval_prob(&mut mdp, &props[2]),
        0.0,
        1e-10,
        "zero-nd U<=0 false",
    );
    assert_close(
        eval_prob(&mut mdp, &props[3]),
        1.0,
        1e-10,
        "zero-nd U<=0 true",
    );
    assert_close(eval_prob(&mut mdp, &props[4]), 1.0, 1e-10, "zero-nd Pmax F");
    assert_close(eval_prob(&mut mdp, &props[5]), 1.0, 1e-10, "zero-nd Pmin F");
    assert_close(eval_prob(&mut mdp, &props[6]), 0.0, 1e-10, "zero-nd Pmax G");

    match evaluate_mdp_property_at_initial_state(&mut mdp, &props[7]).expect("reward eval") {
        PropertyEvaluation::Unsupported(reason) => {
            assert_eq!(reason, "Reward properties are not supported yet");
        }
        PropertyEvaluation::Probability(v) => panic!("Expected unsupported, got {v}"),
    }
}
