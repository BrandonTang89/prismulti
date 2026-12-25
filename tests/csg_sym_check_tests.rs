use std::collections::HashMap;
use std::fs;

use prismulti::analyze::analyse_csg;
use prismulti::constr_symbolic::build_symbolic_csg;
use prismulti::parser::{parse_csg, parse_csg_props};
use prismulti::sym_check::{PropertyEvaluation, evaluate_csg_property_at_initial_state};
use prismulti::symbolic_csg::SymbolicCSG;

const TOL: f64 = 1e-6;

fn build_csg_with_props(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) -> SymbolicCSG {
    let model_str =
        fs::read_to_string(model_path).unwrap_or_else(|e| panic!("read {model_path}: {e}"));
    let prop_str =
        fs::read_to_string(prop_path).unwrap_or_else(|e| panic!("read {prop_path}: {e}"));

    let mut ast = parse_csg(&model_str).unwrap_or_else(|e| panic!("parse {model_path}: {e}"));
    let (mut prop_consts, mut props) =
        parse_csg_props(&prop_str).unwrap_or_else(|e| panic!("parse {prop_path}: {e}"));
    ast.constants.append(&mut prop_consts);
    ast.properties.append(&mut props);

    let overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let info =
        analyse_csg(&mut ast, &overrides).unwrap_or_else(|e| panic!("analyse {model_path}: {e}"));
    build_symbolic_csg(ast, info)
}

fn assert_prob_close(csg: &mut SymbolicCSG, prop_idx_1_based: usize, expected: f64, label: &str) {
    let prop = csg.ast.properties[prop_idx_1_based - 1].clone();
    match evaluate_csg_property_at_initial_state(csg, &prop)
        .unwrap_or_else(|e| panic!("{label} prop #{prop_idx_1_based} ({prop}) failed: {e}"))
    {
        PropertyEvaluation::Probability(actual) => {
            assert!(
                (actual - expected).abs() <= TOL,
                "{label} prop #{prop_idx_1_based} ({prop}): expected {expected}, got {actual} (diff={})",
                (actual - expected).abs()
            );
        }
        other => {
            panic!("{label} prop #{prop_idx_1_based} ({prop}): expected Probability, got {other:?}")
        }
    }
}

fn assert_unsupported(csg: &mut SymbolicCSG, prop_idx_1_based: usize, label: &str) {
    let prop = csg.ast.properties[prop_idx_1_based - 1].clone();
    match evaluate_csg_property_at_initial_state(csg, &prop)
        .unwrap_or_else(|e| panic!("{label} prop #{prop_idx_1_based} ({prop}) errored: {e}"))
    {
        PropertyEvaluation::Unsupported(_) => {}
        other => {
            panic!("{label} prop #{prop_idx_1_based} ({prop}): expected Unsupported, got {other:?}")
        }
    }
}

#[test]
fn csg_next_operator_regression_suite() {
    // 1. Single player with idle action.
    {
        let mut csg = build_csg_with_props(
            "tests/csg/csg_single_player_idle_act.prism",
            "tests/csg/csg_single_player_next.prop",
            &[],
        );
        assert_prob_close(&mut csg, 1, 1.0, "single_player_next");
    }

    // 2. Two player independent.
    {
        let mut csg = build_csg_with_props(
            "tests/csg/csg_two_player_indep.prism",
            "tests/csg/csg_two_player_indep.prop",
            &[],
        );
        assert_prob_close(&mut csg, 1, 0.0, "two_player_indep");
        assert_prob_close(&mut csg, 2, 1.0, "two_player_indep");
        assert_prob_close(&mut csg, 3, 0.7, "two_player_indep");
    }

    // 3. Two player independent with randomization.
    {
        let mut csg = build_csg_with_props(
            "tests/csg/csg_two_player_indep_random.prism",
            "tests/csg/csg_two_player_indep_random.prop",
            &[],
        );
        assert_prob_close(&mut csg, 1, 0.7, "two_player_indep_random");
        assert_prob_close(&mut csg, 2, 0.6, "two_player_indep_random");
    }

    // 4. Two player dependent.
    {
        let mut csg = build_csg_with_props(
            "tests/csg/csg_two_player_dep.prism",
            "tests/csg/csg_two_player_dep.prop",
            &[],
        );
        assert_prob_close(&mut csg, 1, 0.6, "two_player_dep");
        assert_prob_close(&mut csg, 2, 0.5, "two_player_dep");
    }

    // 5. Three player next (coalitions <<1>>, <<2,3>>, <<1,2>>, <<1,3>>).
    {
        let mut csg = build_csg_with_props(
            "tests/csg/csg_three_player.prism",
            "tests/csg/csg_three_player.prop",
            &[],
        );
        assert_prob_close(&mut csg, 1, 0.0, "three_player");
        assert_prob_close(&mut csg, 2, 0.5, "three_player");
        assert_prob_close(&mut csg, 3, 0.0, "three_player");
        assert_prob_close(&mut csg, 4, 0.6, "three_player");
    }
}

#[test]
fn csg_precomputation_prob0_and_prob1_tests() {
    {
        let mut csg0 = build_csg_with_props(
            "tests/csg/csg_precomp0_test.prism",
            "tests/csg/csg_precomp0_test.prop",
            &[],
        );
        assert_prob_close(&mut csg0, 1, 0.0, "precomp0");
    }

    {
        let mut csg1 = build_csg_with_props(
            "tests/csg/csg_precomp1_test.prism",
            "tests/csg/csg_precomp1_test.prop",
            &[],
        );
        assert_prob_close(&mut csg1, 1, 1.0, "precomp1");
    }
}

#[test]
fn csg_rps2_and_rps2_rounds_properties() {
    {
        let mut rps2 =
            build_csg_with_props("tests/csg/rps2.prism", "tests/csg/rps2.prop", &[("k", "1")]);
        assert_prob_close(&mut rps2, 1, 1.0, "rps2");
        assert_prob_close(&mut rps2, 2, 1.0, "rps2");
        assert_prob_close(&mut rps2, 3, 0.5, "rps2");
        assert_prob_close(&mut rps2, 4, 0.5, "rps2");
        assert_unsupported(&mut rps2, 5, "rps2");
        assert_unsupported(&mut rps2, 6, "rps2");
        assert_prob_close(&mut rps2, 7, 1.0 / 3.0, "rps2");
        assert_unsupported(&mut rps2, 8, "rps2");
    }

    // 4-round RPS: prob of winning at least 1 of 4 rounds = 1 - (2/3)^4 = 65/81 ≈ 0.8024691358024691.
    {
        let mut rps_rounds = build_csg_with_props(
            "tests/csg/rps2_rounds.prism",
            "tests/csg/rps2_rounds.prop",
            &[("k", "4")],
        );
        assert_prob_close(&mut rps_rounds, 1, 65.0 / 81.0, "rps2_rounds(k=4)");
        assert_prob_close(&mut rps_rounds, 2, 65.0 / 81.0, "rps2_rounds(k=4)");
        assert_unsupported(&mut rps_rounds, 3, "rps2_rounds(k=4)");
        assert_unsupported(&mut rps_rounds, 4, "rps2_rounds(k=4)");
    }
}

#[test]
fn csg_jamming4_benchmark_probability_and_unsupported_reward() {
    let mut jam = build_csg_with_props(
        "tests/csg/jamming4.prism",
        "tests/csg/jamming.prop",
        &[("slots", "2")],
    );
    assert_prob_close(&mut jam, 1, 0.9375, "jamming4(slots=2)");
    assert_unsupported(&mut jam, 2, "jamming4(slots=2)");
}

#[test]
fn csg_aloha_backoff2_and_backoff3_benchmarks() {
    {
        let mut aloha2 = build_csg_with_props(
            "tests/csg/aloha_backoff2.prism",
            "tests/csg/aloha_backoff2.prop",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        assert_unsupported(&mut aloha2, 1, "aloha_backoff2");
        assert_prob_close(&mut aloha2, 2, 0.5576923076923076, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 3, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 4, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 5, "aloha_backoff2");
    }

    {
        let mut aloha3 = build_csg_with_props(
            "tests/csg/aloha_backoff3.prism",
            "tests/csg/aloha_backoff3.prop",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        assert_unsupported(&mut aloha3, 1, "aloha_backoff3");
        assert_unsupported(&mut aloha3, 2, "aloha_backoff3");
        assert_prob_close(&mut aloha3, 3, 0.2583387355206112, "aloha_backoff3");
        assert_unsupported(&mut aloha3, 5, "aloha_backoff3");
    }
}

#[test]
fn csg_robot_coordination2_bounded_and_unbounded_until() {
    let mut robot = build_csg_with_props(
        "tests/csg/robot_coordination2.prism",
        "tests/csg/robot_coordination2.prop",
        &[("l", "4"), ("q", "0.1"), ("k", "6")],
    );

    let prop0 = robot.ast.properties[0].clone();
    let prop1 = robot.ast.properties[1].clone();
    let p_unbounded = match evaluate_csg_property_at_initial_state(&mut robot, &prop0)
        .expect("robot unbounded until")
    {
        PropertyEvaluation::Probability(v) => v,
        other => panic!("expected Probability, got {other:?}"),
    };
    let p_bounded = match evaluate_csg_property_at_initial_state(&mut robot, &prop1)
        .expect("robot bounded until")
    {
        PropertyEvaluation::Probability(v) => v,
        other => panic!("expected Probability, got {other:?}"),
    };

    assert!(
        (0.0..=1.0).contains(&p_unbounded) && p_unbounded > 0.5,
        "unexpected robot unbounded prob: {p_unbounded}"
    );
    assert!(
        (0.0..=1.0).contains(&p_bounded) && p_bounded <= p_unbounded + TOL,
        "bounded prob {p_bounded} must not exceed unbounded prob {p_unbounded}"
    );
    // Reward and nonzero-sum queries report Unsupported cleanly.
    for idx in 3..=7 {
        assert_unsupported(&mut robot, idx, "robot_coordination2");
    }
}

#[test]
fn csg_release_globally_and_empty_total_coalitions() {
    let model_str = fs::read_to_string("tests/csg/rps2.prism").expect("read rps2");
    let prop_str = r#"
        // Globally / bounded Globally via Release duality
        <<player1>> Pmax=? [ G win!=2 ]
        <<player1>> Pmax=? [ G<=1 win!=2 ]
        <<player1>> Pmax=? [ G<=2 win!=2 ]
        // Explicit Release: win=1 R win!=2 == "either never win=2, or win=1 happens before/at win=2"
        // Wait: in RPS `win=1` and `win=2` are disjoint; in round 1 prob(win=1)=1/3, prob(win=0)=1/3, prob(win=2)=1/3.
        // Wait: once win=1 happens, release is satisfied immediately; so Pmax[win=1 R win!=2] = Pmax[win!=2 U win=1] = 0.5!
        <<player1>> Pmax=? [ win=1 R win!=2 ]
        // Total coalition <<*>> (valTrivial max) and empty coalition <<>> (valTrivial min)
        <<*>> Pmax=? [ X win=1 ]
        <<>> Pmax=? [ X win=1 ]
        <<*>> Pmin=? [ X win=1 ]
        <<>> Pmin=? [ X win=1 ]
        <<player1, player2>> Pmax=? [ F win=1 ]
        <<>> Pmax=? [ F win=1 ]
    "#;

    let mut ast = parse_csg(&model_str).expect("parse rps2");
    let (_, mut props) = parse_csg_props(prop_str).expect("parse custom rps2 props");
    ast.properties.append(&mut props);
    let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse rps2");
    let mut csg = build_symbolic_csg(ast, info);

    // Pmax[G win!=2]: player 2 can win with prob 1/3 each round, so staying safe forever has prob 0.
    assert_prob_close(&mut csg, 1, 0.0, "rps2 G");
    // Pmax[G<=1 win!=2]: at step 0 win=-1!=2; at step 1 win!=2 with prob 2/3.
    assert_prob_close(&mut csg, 2, 2.0 / 3.0, "rps2 G<=1");
    // Pmax[G<=2 win!=2]: (2/3)^2 = 4/9.
    assert_prob_close(&mut csg, 3, 4.0 / 9.0, "rps2 G<=2");
    // Pmax[win=1 R win!=2]: 1 - Pmax_{p2}[!win=1 U win=2] = 1 - 0.5 = 0.5.
    assert_prob_close(&mut csg, 4, 0.5, "rps2 R");
    // Total/empty coalitions (valTrivial).
    assert_prob_close(&mut csg, 5, 1.0, "rps2 <<*>> Pmax X");
    assert_prob_close(&mut csg, 6, 0.0, "rps2 <<>> Pmax X");
    assert_prob_close(&mut csg, 7, 0.0, "rps2 <<*>> Pmin X");
    assert_prob_close(&mut csg, 8, 1.0, "rps2 <<>> Pmin X");
    assert_prob_close(&mut csg, 9, 1.0, "rps2 <<p1,p2>> Pmax F");
    assert_prob_close(&mut csg, 10, 0.0, "rps2 <<>> Pmax F");
}
