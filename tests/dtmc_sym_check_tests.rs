use anyhow::Result;
use prismulti::analyze::analyse_dtmc;
use prismulti::ast::DTMCProperty;
use prismulti::parser::{parse_dtmc, parse_dtmc_props};
use prismulti::sym_check::{PropertyEvaluation, evaluate_property_at_initial_state};
use prismulti::symbolic_dtmc::SymbolicDTMC;
use std::collections::HashMap;

fn read_file(path: &str) -> Result<String> {
    Ok(std::fs::read_to_string(path)?)
}

fn construct_symbolic_dtmc_with_props(
    model_path: &str,
    prop_path: &str,
    const_overrides: &HashMap<String, String>,
) -> Result<SymbolicDTMC> {
    let model_str = read_file(model_path)?;
    let prop_str = read_file(prop_path)?;

    construct_symbolic_dtmc_from_strs(&model_str, &prop_str, const_overrides)
}

fn construct_symbolic_dtmc_from_strs(
    model_str: &str,
    prop_str: &str,
    const_overrides: &HashMap<String, String>,
) -> Result<SymbolicDTMC> {
    let mut ast = parse_dtmc(model_str)?;
    let (mut prop_constants, mut properties) = parse_dtmc_props(prop_str)?;
    ast.constants.append(&mut prop_constants);
    ast.properties.append(&mut properties);

    let info = analyse_dtmc(&mut ast, const_overrides)?;
    Ok(prismulti::constr_symbolic::build_symbolic_dtmc(ast, info))
}

fn eval_prob(dtmc: &mut SymbolicDTMC, prop: &DTMCProperty) -> f64 {
    match evaluate_property_at_initial_state(dtmc, prop).expect("Property checking failed") {
        PropertyEvaluation::Probability(value) => value,
        PropertyEvaluation::Unsupported(reason) => {
            panic!("Expected probability, got unsupported: {reason}")
        }
    }
}

fn assert_close(actual: f64, expected: f64, eps: f64) {
    assert!(
        (actual - expected).abs() <= eps,
        "Expected {} but got {} (eps={})",
        expected,
        actual,
        eps
    );
}

#[test]
fn dtmc_knuth_die_unbounded_until_property_probability() {
    for x in 1..=6 {
        let mut const_overrides = HashMap::new();
        const_overrides.insert("x".to_string(), x.to_string());
        let mut dtmc = construct_symbolic_dtmc_with_props(
            "tests/dtmc/knuth_die.prism",
            "tests/dtmc/knuth_die.prop",
            &const_overrides,
        )
        .expect("Failed to construct symbolic DTMC with properties");

        let property = {
            let properties = dtmc.ast.properties.clone();
            properties[0].clone()
        };

        match evaluate_property_at_initial_state(&mut dtmc, &property)
            .expect("Property checking failed")
        {
            PropertyEvaluation::Probability(value) => assert_close(value, 1.0 / 6.0, 1e-10),
            PropertyEvaluation::Unsupported(reason) => {
                panic!("Expected probability, got {reason}")
            }
        }
    }
}

#[test]
fn dtmc_knuth_die_next_property_probability() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("x".to_string(), "1".to_string());
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/knuth_die.prism",
        "tests/dtmc/knuth_die.prop",
        &const_overrides,
    )
    .expect("Failed to construct symbolic DTMC with properties");

    let property = {
        let properties = dtmc.ast.properties.clone();
        properties[1].clone()
    };
    match evaluate_property_at_initial_state(&mut dtmc, &property)
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 0.5, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }
}

#[test]
fn dtmc_knuth_die_bounded_until_property_probability() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("x".to_string(), "1".to_string());
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/knuth_die.prism",
        "tests/dtmc/knuth_die.prop",
        &const_overrides,
    )
    .expect("Failed to construct symbolic DTMC with properties");

    let property = {
        let properties = dtmc.ast.properties.clone();
        properties[2].clone()
    };
    match evaluate_property_at_initial_state(&mut dtmc, &property)
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 0.75, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }
}

#[test]
fn dtmc_knuth_two_dice_reachability_probability() {
    let cases = [
        (4, 0.0833333320915699_f64),
        (3, 0.0555555522441864_f64),
        (2, 0.0277777761220932_f64),
        (1, 0.0_f64),
    ];

    for (x, expected) in cases {
        let mut const_overrides = HashMap::new();
        const_overrides.insert("x".to_string(), x.to_string());
        let mut dtmc = construct_symbolic_dtmc_with_props(
            "tests/dtmc/knuth_two_dice.prism",
            "tests/dtmc/knuth_two_dice.prop",
            &const_overrides,
        )
        .expect("Failed to construct symbolic DTMC with properties");

        let property = {
            let properties = dtmc.ast.properties.clone();
            properties[0].clone()
        };

        match evaluate_property_at_initial_state(&mut dtmc, &property)
            .expect("Property checking failed")
        {
            PropertyEvaluation::Probability(value) => assert_close(value, expected, 5e-9),
            PropertyEvaluation::Unsupported(reason) => {
                panic!("Expected probability, got {reason}")
            }
        }
    }
}

#[test]
fn dtmc_brp_property_probabilities_with_constants() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("N".to_string(), "2".to_string());
    const_overrides.insert("MAX".to_string(), "3".to_string());

    let expected_probabilities = [
        0.0_f64,
        0.0_f64,
        1.5772293325415632e-6_f64,
        7.886142909415634e-7_f64,
        0.0_f64,
        1.6000000000000003e-7_f64,
    ];

    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/brp.prism",
        "tests/dtmc/brp.prop",
        &const_overrides,
    )
    .expect("Failed to construct symbolic DTMC with properties");

    for (idx, expected) in expected_probabilities.iter().enumerate() {
        let property = {
            let properties = dtmc.ast.properties.clone();
            properties[idx].clone()
        };

        match evaluate_property_at_initial_state(&mut dtmc, &property)
            .expect("Property checking failed")
        {
            PropertyEvaluation::Probability(value) => {
                assert_close(value, *expected, 1e-10);
            }
            PropertyEvaluation::Unsupported(reason) => {
                panic!("Expected probability, got {reason}")
            }
        }
    }
}

#[test]
fn dtmc_leader3_2_properties_with_constants() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("L".to_string(), "3".to_string());

    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/leader3_2.prism",
        "tests/dtmc/leader.prop",
        &const_overrides,
    )
    .expect("Failed to construct symbolic DTMC with properties");

    let properties = dtmc.ast.properties.clone();
    assert_eq!(properties.len(), 5);

    match evaluate_property_at_initial_state(&mut dtmc, &properties[0])
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 1.0, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }

    match evaluate_property_at_initial_state(&mut dtmc, &properties[1])
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 0.984375, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }

    match evaluate_property_at_initial_state(&mut dtmc, &properties[2])
        .expect("Property checking failed")
    {
        PropertyEvaluation::Unsupported(reason) => {
            assert_eq!(reason, "Reward properties are not supported yet")
        }
        PropertyEvaluation::Probability(value) => {
            panic!("Expected unsupported reward property, got probability {value}")
        }
    }

    match evaluate_property_at_initial_state(&mut dtmc, &properties[3])
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 0.0, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }

    match evaluate_property_at_initial_state(&mut dtmc, &properties[4])
        .expect("Property checking failed")
    {
        PropertyEvaluation::Probability(value) => assert_close(value, 0.015625, 1e-10),
        PropertyEvaluation::Unsupported(reason) => panic!("Expected probability, got {reason}"),
    }
}

#[test]
fn dtmc_knuth_two_dice_unnamed_reward_unsupported() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("x".to_string(), "4".to_string());
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/knuth_two_dice.prism",
        "tests/dtmc/knuth_two_dice.prop",
        &const_overrides,
    )
    .expect("Failed to construct knuth_two_dice");

    let properties = dtmc.ast.properties.clone();
    assert_eq!(properties.len(), 2);

    match evaluate_property_at_initial_state(&mut dtmc, &properties[1])
        .expect("Reward property evaluation failed")
    {
        PropertyEvaluation::Unsupported(reason) => {
            assert_eq!(reason, "Reward properties are not supported yet");
        }
        PropertyEvaluation::Probability(v) => {
            panic!("Expected unsupported reward property, got {v}");
        }
    }
}

#[test]
fn dtmc_simple2_all_13_pctl_properties_and_general_release() {
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/simple2_dtmc.prism",
        "tests/dtmc/simple2_dtmc.prop",
        &HashMap::new(),
    )
    .expect("Failed to construct simple2_dtmc");

    // Official PRISM results from `prism-tests/functionality/verify/dtmcs/dtmc_pctl.prism.props`.
    let expected = [
        0.5,           // X s=1
        1.0 / 6.0,     // F s=2
        1.0 / 3.0,     // F s=2|s=4
        0.0,           // F<=0 s=2
        0.125,         // F<=2 s=2
        0.125,         // F<=3 s=2
        0.125,         // F<4 s=2
        0.16650390625, // F<=10 s=2
        0.0,           // G s<2
        0.0625,        // G<=4 s<2
        0.5,           // s!=1 U s=3
        0.5,           // s!=1 U<=1 s=3
        0.5,           // s!=1 U<=8 s=3
    ];

    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());
    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-9,
            "simple2_dtmc prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
    drop(dtmc);

    // General Release (`phi1 != false`), both unbounded and bounded:
    // - `s=3 R s!=4` = 1 - P[s!=3 U s=4] = 1 - 1/6 = 5/6
    // - `s=3 R<=2 s!=4` = 1 - P[s!=3 U<=2 s=4] = 1 - 1/8 = 7/8
    // - `s=1 R s!=3` = 1 - P[s!=1 U s=3] = 1 - 1/2 = 1/2 (differs from G s!=3 = 1/3)
    // - `s=1 R<2 s!=3` = 1 - P[s!=1 U<=1 s=3] = 1 - 1/2 = 1/2
    let model_str = read_file("tests/dtmc/simple2_dtmc.prism").expect("read simple2_dtmc");
    let release_props = r#"
P=? [ s=3 R s!=4 ]
P=? [ s=3 R<=2 s!=4 ]
P=? [ s=1 R s!=3 ]
P=? [ s=1 R<2 s!=3 ]
"#;
    let mut dtmc_rel =
        construct_symbolic_dtmc_from_strs(&model_str, release_props, &HashMap::new())
            .expect("construct simple2_dtmc with release props");
    let rel_props = dtmc_rel.ast.properties.clone();
    assert_close(eval_prob(&mut dtmc_rel, &rel_props[0]), 5.0 / 6.0, 1e-9);
    assert_close(eval_prob(&mut dtmc_rel, &rel_props[1]), 0.875, 1e-10);
    assert_close(eval_prob(&mut dtmc_rel, &rel_props[2]), 0.5, 1e-10);
    assert_close(eval_prob(&mut dtmc_rel, &rel_props[3]), 0.5, 1e-10);
}

#[test]
fn dtmc_pctl_until_all_5_properties() {
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/pctl_until.prism",
        "tests/dtmc/pctl_until.prop",
        &HashMap::new(),
    )
    .expect("Failed to construct pctl_until DTMC");

    let expected = [0.6, 0.0, 0.0, 0.6, 0.0];
    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());

    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-10,
            "pctl_until prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
}

#[test]
fn dtmc_bounded_reach_1_bounds_and_negative_bound_errors() {
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/bounded_reach_1.prism",
        "tests/dtmc/bounded_reach_1.prop",
        &HashMap::new(),
    )
    .expect("Failed to construct bounded_reach_1 DTMC");

    let expected = [
        // G<1..4 s<2
        1.0, 1.0, 0.0, 0.0, // G<=0..4 s<2
        1.0, 1.0, 0.0, 0.0, 0.0, // F<1..4 s=2
        0.0, 0.0, 1.0, 1.0, // F<=0..4 s=2
        0.0, 0.0, 1.0, 1.0, 1.0, // Release bounds
        1.0, 0.0, 1.0, 0.0, 0.0,
    ];

    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());
    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-10,
            "bounded_reach_1 prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
    drop(dtmc);

    // Negative bounds (`G<0` and `F<0` desugar to `0 - 1 = -1`) must be rejected during analysis.
    let model_str = read_file("tests/dtmc/bounded_reach_1.prism").expect("read bounded_reach_1");
    for neg_prop in ["P=? [ G<0 s<2 ]\n", "P=? [ F<0 s=2 ]\n"] {
        let err = construct_symbolic_dtmc_from_strs(&model_str, neg_prop, &HashMap::new())
            .err()
            .unwrap_or_else(|| panic!("expected negative-bound error for `{neg_prop}`"));
        assert!(
            err.to_string().contains("non-negative integer literal"),
            "unexpected error for `{neg_prop}`: {err}"
        );
    }
}

#[test]
fn dtmc_bounded_reach_2_transient_self_loop_jacobi() {
    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/bounded_reach_2.prism",
        "tests/dtmc/bounded_reach_2.prop",
        &HashMap::new(),
    )
    .expect("Failed to construct bounded_reach_2 DTMC");

    let expected = [0.984375, 1.0, 0.015625];
    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());
    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-10,
            "bounded_reach_2 prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
}

#[test]
fn dtmc_herman3_sync_renamed_properties() {
    // From initial state (0,0,0), 1-token stability is `!(x1=x2 & x2=x3)` (absorbing),
    // entered from all-equal states with probability 3/4 each step.
    let model_str = read_file("tests/dtmc/herman3.prism").expect("read herman3");
    let props_str = r#"
P=? [ X !(x1=x2 & x2=x3) ]
P=? [ F<=1 !(x1=x2 & x2=x3) ]
P=? [ F<=2 !(x1=x2 & x2=x3) ]
P=? [ F<=4 !(x1=x2 & x2=x3) ]
P=? [ F !(x1=x2 & x2=x3) ]
P=? [ G (x1=x2 & x2=x3) ]
P=? [ G<=3 (x1=x2 & x2=x3) ]
"#;

    let mut dtmc = construct_symbolic_dtmc_from_strs(&model_str, props_str, &HashMap::new())
        .expect("Failed to construct herman3 with properties");

    let expected = [0.75, 0.75, 15.0 / 16.0, 255.0 / 256.0, 1.0, 0.0, 1.0 / 64.0];
    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());
    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-10,
            "herman3 prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
}

#[test]
fn dtmc_edge_cases_unif_dead_end_and_short_circuits() {
    // 1. Concurrent enabled actions resolved uniformly by `dd::unif`, plus dead-end state (1, 1).
    let model = r#"
dtmc

module m1
    x : [0..1] init 0;
    [a] x=0 -> (x'=1);
endmodule

module m2
    y : [0..1] init 0;
    [b] y=0 -> (y'=1);
endmodule
"#;
    // From (0,0): [a] -> (1,0) with prob 0.5, [b] -> (0,1) with prob 0.5.
    // From (1,0): [b] -> (1,1) with prob 1.0.
    // From (0,1): [a] -> (1,1) with prob 1.0.
    // From (1,1): dead-end -> self-loop with prob 1.0.
    let props_str = r#"
P=? [ X (x=1 & y=0) ]
P=? [ X (x=0 & y=1) ]
P=? [ F (x=1 & y=1) ]
P=? [ F<=1 (x=1 & y=1) ]
P=? [ F<=2 (x=1 & y=1) ]
P=? [ G (x=0 | y=0) ]
P=? [ false U (x=1 & y=1) ]
P=? [ false U (x=0 & y=0) ]
P=? [ true U true ]
P=? [ true U false ]
P=? [ true U<=0 (x=0 & y=0) ]
P=? [ true U<=0 (x=1 & y=1) ]
"#;
    let mut dtmc = construct_symbolic_dtmc_from_strs(model, props_str, &HashMap::new())
        .expect("Failed to construct concurrent/dead-end DTMC");

    let expected = [
        0.5, // X (1,0) via unif
        0.5, // X (0,1) via unif
        1.0, // F dead-end (1,1)
        0.0, // F<=1 (1,1)
        1.0, // F<=2 (1,1)
        0.0, // G (x=0 | y=0)
        0.0, // false U (1,1) (prob0 short-circuit)
        1.0, // false U (0,0) (holds at init)
        1.0, // true U true (prob1 short-circuit)
        0.0, // true U false
        1.0, // true U<=0 (0,0) (k=0 true)
        0.0, // true U<=0 (1,1) (k=0 false)
    ];

    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), expected.len());
    for (idx, (prop, &exp)) in props.iter().zip(expected.iter()).enumerate() {
        let actual = eval_prob(&mut dtmc, prop);
        assert!(
            (actual - exp).abs() <= 1e-10,
            "edge-case prop #{} ({prop}): expected {exp}, got {actual}",
            idx + 1
        );
    }
}

#[test]
fn dtmc_tier2_leader4_4_properties() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("L".to_string(), "3".to_string());

    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/leader4_4.prism",
        "tests/dtmc/leader.prop",
        &const_overrides,
    )
    .expect("Failed to construct leader4_4");

    // Per round with N=4, K=4: 40/256 = 5/32 chance of no unique id ->
    // within L=3 rounds, failure prob is (5/32)^3 = 125/32768.
    let fail_3 = (5.0_f64 / 32.0).powi(3);
    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), 5);

    assert_close(eval_prob(&mut dtmc, &props[0]), 1.0, 1e-10);
    assert_close(eval_prob(&mut dtmc, &props[1]), 1.0 - fail_3, 1e-10);
    assert!(matches!(
        evaluate_property_at_initial_state(&mut dtmc, &props[2]).expect("reward eval"),
        PropertyEvaluation::Unsupported("Reward properties are not supported yet")
    ));
    assert_close(eval_prob(&mut dtmc, &props[3]), 0.0, 1e-10);
    assert_close(eval_prob(&mut dtmc, &props[4]), fail_3, 1e-10);
}

#[test]
fn dtmc_tier2_crowds_positive_property() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("TotalRuns".to_string(), "3".to_string());
    const_overrides.insert("CrowdSize".to_string(), "5".to_string());

    let mut dtmc = construct_symbolic_dtmc_with_props(
        "tests/dtmc/crowds.prism",
        "tests/dtmc/crowds.prop",
        &const_overrides,
    )
    .expect("Failed to construct crowds DTMC");

    let props = dtmc.ast.properties.clone();
    assert_eq!(props.len(), 1);
    assert_close(eval_prob(&mut dtmc, &props[0]), 0.052962534914338694, 1e-8);
}
