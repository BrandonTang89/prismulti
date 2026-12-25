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

fn assert_reward_close(csg: &mut SymbolicCSG, prop_idx_1_based: usize, expected: f64, label: &str) {
    let prop = csg.ast.properties[prop_idx_1_based - 1].clone();
    match evaluate_csg_property_at_initial_state(csg, &prop)
        .unwrap_or_else(|e| panic!("{label} prop #{prop_idx_1_based} ({prop}) failed: {e}"))
    {
        PropertyEvaluation::Reward(actual) => {
            assert!(
                actual.is_finite() && (actual - expected).abs() <= TOL,
                "{label} prop #{prop_idx_1_based} ({prop}): expected Reward({expected}), got Reward({actual}) (diff={})",
                (actual - expected).abs()
            );
        }
        other => {
            panic!("{label} prop #{prop_idx_1_based} ({prop}): expected Reward, got {other:?}")
        }
    }
}

fn assert_reward_inf(csg: &mut SymbolicCSG, prop_idx_1_based: usize, label: &str) {
    let prop = csg.ast.properties[prop_idx_1_based - 1].clone();
    match evaluate_csg_property_at_initial_state(csg, &prop)
        .unwrap_or_else(|e| panic!("{label} prop #{prop_idx_1_based} ({prop}) failed: {e}"))
    {
        PropertyEvaluation::Reward(actual) => {
            assert!(
                actual == f64::INFINITY,
                "{label} prop #{prop_idx_1_based} ({prop}): expected Reward(+inf), got Reward({actual})"
            );
        }
        other => {
            panic!(
                "{label} prop #{prop_idx_1_based} ({prop}): expected Reward(+inf), got {other:?}"
            )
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
        // `rps2.prism` uses signed {-1, 0, +1} transition rewards; C<=k and I=k handle negative rewards.
        let mut rps2 =
            build_csg_with_props("tests/csg/rps2.prism", "tests/csg/rps2.prop", &[("k", "6")]);
        assert_prob_close(&mut rps2, 1, 1.0, "rps2");
        assert_prob_close(&mut rps2, 2, 1.0, "rps2");
        assert_prob_close(&mut rps2, 3, 0.5, "rps2");
        assert_prob_close(&mut rps2, 4, 0.5, "rps2");
        assert_reward_close(&mut rps2, 5, 0.0, "rps2(k=6) C<=6 utility1");
        assert_reward_close(&mut rps2, 6, 0.0, "rps2(k=6) C<=6 utility2");
        assert_prob_close(&mut rps2, 7, 1.0 / 3.0, "rps2");
        assert_reward_close(&mut rps2, 8, 0.0, "rps2 I=1 utility1");
    }

    // 4-round RPS: prob of winning at least 1 of 4 rounds = 1 - (2/3)^4 = 65/81 ≈ 0.8024691358024691.
    // Props 3 and 4 are `F rounds=k` over signed {-1, +1} rewards, which must be rejected cleanly.
    {
        let mut rps_rounds = build_csg_with_props(
            "tests/csg/rps2_rounds.prism",
            "tests/csg/rps2_rounds.prop",
            &[("k", "4")],
        );
        assert_prob_close(&mut rps_rounds, 1, 65.0 / 81.0, "rps2_rounds(k=4)");
        assert_prob_close(&mut rps_rounds, 2, 65.0 / 81.0, "rps2_rounds(k=4)");
        for idx in [3usize, 4] {
            let prop = rps_rounds.ast.properties[idx - 1].clone();
            let err = evaluate_csg_property_at_initial_state(&mut rps_rounds, &prop)
                .expect_err("F phi with negative rewards must return Err");
            assert!(
                err.to_string().contains("non-negative"),
                "unexpected error for rps2_rounds prop #{idx}: {err}"
            );
        }
    }
}

#[test]
fn csg_jamming4_benchmark_probability_and_reward() {
    {
        let mut jam = build_csg_with_props(
            "tests/csg/jamming4.prism",
            "tests/csg/jamming.prop",
            &[("slots", "2")],
        );
        assert_prob_close(&mut jam, 1, 0.9375, "jamming4(slots=2)");
        // Exact analytical value: 3/4 * (1 + 33/128) + 1/4 * (3/4) = 579/512 = 1.130859375.
        assert_reward_close(&mut jam, 2, 579.0 / 512.0, "jamming4(slots=2)");
    }

    // Reference from PRISM-games `tests_def.py`: jamming4(slots=10) prop 2 = 5.298438198048.
    {
        let mut jam10 = build_csg_with_props(
            "tests/csg/jamming4.prism",
            "tests/csg/jamming.prop",
            &[("slots", "10")],
        );
        assert_reward_close(&mut jam10, 2, 5.298438198048, "jamming4(slots=10)");
    }

    // Jamming 6 (4x4 channel/jammer game from Thesis Table 6.4): verify probability & reward solve cleanly.
    {
        let mut jam6 = build_csg_with_props(
            "tests/csg/jamming6.prism",
            "tests/csg/jamming.prop",
            &[("slots", "4")],
        );
        let p1 = jam6.ast.properties[0].clone();
        let p2 = jam6.ast.properties[1].clone();
        match evaluate_csg_property_at_initial_state(&mut jam6, &p1).expect("jamming6 prop 1") {
            PropertyEvaluation::Probability(v) => {
                assert!((0.0..=1.0).contains(&v) && v > 0.5, "unexpected prob: {v}");
            }
            other => panic!("expected Probability, got {other:?}"),
        }
        match evaluate_csg_property_at_initial_state(&mut jam6, &p2).expect("jamming6 prop 2") {
            PropertyEvaluation::Reward(v) => {
                assert!(
                    v.is_finite() && (1.0..=4.0).contains(&v),
                    "unexpected reward: {v}"
                );
            }
            other => panic!("expected Reward, got {other:?}"),
        }
    }
}

#[test]
fn csg_aloha_backoff2_and_backoff3_benchmarks() {
    {
        let mut aloha2 = build_csg_with_props(
            "tests/csg/aloha_backoff2.prism",
            "tests/csg/aloha_backoff2.prop",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        // Prop 1: `<<usr1>> R{"time"}min=? [F (s1=3 & t<=D)]` is +inf since Pmax < 1.
        assert_reward_inf(&mut aloha2, 1, "aloha_backoff2");
        assert_prob_close(&mut aloha2, 2, 0.5576923076923076, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 3, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 4, "aloha_backoff2");
        assert_unsupported(&mut aloha2, 5, "aloha_backoff2");
    }

    // References from PRISM-games `tests_def.py`:
    //   aloha_backoff3(bcmax=2, D=2, q=0.8) prop 1 = 4.554330916955639, prop 2 = 5.0576551101248395.
    {
        let mut aloha3 = build_csg_with_props(
            "tests/csg/aloha_backoff3.prism",
            "tests/csg/aloha_backoff3.prop",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        assert_reward_close(&mut aloha3, 1, 4.554330916955639, "aloha_backoff3");
        assert_reward_close(&mut aloha3, 2, 5.0576551101248395, "aloha_backoff3");
        assert_prob_close(&mut aloha3, 3, 0.2583387355206112, "aloha_backoff3");
        assert_unsupported(&mut aloha3, 5, "aloha_backoff3");
    }
}

#[test]
fn csg_robot_coordination2_bounded_unbounded_until_and_reward() {
    let mut robot = build_csg_with_props(
        "tests/csg/robot_coordination2.prism",
        "tests/csg/robot_coordination2.prop",
        &[("l", "4"), ("q", "0.1"), ("k", "6")],
    );

    let prop0 = robot.ast.properties[0].clone();
    let prop1 = robot.ast.properties[1].clone();
    let prop2 = robot.ast.properties[2].clone();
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
    let r_time1 = match evaluate_csg_property_at_initial_state(&mut robot, &prop2)
        .expect("robot time1 reachability reward")
    {
        PropertyEvaluation::Reward(v) => v,
        other => panic!("expected Reward, got {other:?}"),
    };

    assert!(
        (0.0..=1.0).contains(&p_unbounded) && p_unbounded > 0.5,
        "unexpected robot unbounded prob: {p_unbounded}"
    );
    assert!(
        (0.0..=1.0).contains(&p_bounded) && p_bounded <= p_unbounded + TOL,
        "bounded prob {p_bounded} must not exceed unbounded prob {p_unbounded}"
    );
    // Minimum distance on a 4x4 grid is 3 steps (from (0,0) to (3,3) diagonally), so time1 >= 3.
    assert!(
        r_time1.is_finite() && (3.0..20.0).contains(&r_time1),
        "unexpected robot time1 reward on l=4: {r_time1}"
    );
    // Nonzero-sum equilibrium queries report Unsupported cleanly.
    for idx in 4..=7 {
        assert_unsupported(&mut robot, idx, "robot_coordination2");
    }
}

#[test]
fn csg_rock_paper_scissors_instantaneous_and_bounded_cumulative_rewards() {
    // Reference values from PRISM-games `tests_def.py`:
    //   prop 5 (k=6, utility1): 11/3 = 3.6666666666666665
    //   prop 6 (k=6, utility2): 2.0
    //   prop 8 (I=1, utility1): 1/3  = 0.3333333333333333
    {
        let mut rps = build_csg_with_props(
            "tests/csg/csg_rock_paper_scissors.prism",
            "tests/csg/rps2.prop",
            &[("k", "6")],
        );
        assert_reward_close(
            &mut rps,
            5,
            11.0 / 3.0,
            "csg_rock_paper_scissors C<=6 utility1",
        );
        assert_reward_close(&mut rps, 6, 2.0, "csg_rock_paper_scissors C<=6 utility2");
        assert_reward_close(
            &mut rps,
            8,
            1.0 / 3.0,
            "csg_rock_paper_scissors I=1 utility1",
        );
    }

    // Zero-step bounds (`I=0`, `C<=0`), default & 1-based selectors, and `[C]` -> Unsupported.
    {
        let model_str = fs::read_to_string("tests/csg/csg_rock_paper_scissors.prism")
            .expect("read csg_rock_paper_scissors");
        let prop_str = r#"
            <<player1>> Rmax=? [ I=0 ]
            <<player1>> R{1}max=? [ C<=0 ]
            <<player1>> R{1}max=? [ I=1 ]
            <<player2>> R{2}max=? [ C<=3 ]
            <<player1>> R{"utility1"}max=? [ C ]
        "#;
        let mut ast = parse_csg(&model_str).expect("parse");
        let (_, mut props) = parse_csg_props(prop_str).expect("parse props");
        ast.properties.append(&mut props);
        let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse");
        let mut csg = build_symbolic_csg(ast, info);

        assert_reward_close(&mut csg, 1, 0.0, "rps I=0");
        assert_reward_close(&mut csg, 2, 0.0, "rps C<=0");
        assert_reward_close(&mut csg, 3, 1.0 / 3.0, "rps R{1} I=1");
        assert_reward_close(&mut csg, 4, 1.0, "rps R{2} C<=3");
        assert_unsupported(&mut csg, 5, "rps [C]");
    }
}

#[test]
fn csg_ids_simple_reachability_rewards() {
    // References from PRISM-games `tests_def.py` (rounds=10, K=10):
    //   prop 1: 8.047619047622858
    //   prop 2: 0.8333333333333334 (5/6)
    //   prop 3: 0.8333333333333334 (5/6)
    //   prop 4: 0.0
    //   prop 5: 0.0
    let mut ids = build_csg_with_props(
        "tests/csg/ids_simple.prism",
        "tests/csg/ids.prop",
        &[("rounds", "10"), ("K", "10")],
    );
    assert_reward_close(&mut ids, 1, 8.047619047622858, "ids_simple prop 1");
    assert_reward_close(&mut ids, 2, 5.0 / 6.0, "ids_simple prop 2");
    assert_reward_close(&mut ids, 3, 5.0 / 6.0, "ids_simple prop 3");
    assert_reward_close(&mut ids, 4, 0.0, "ids_simple prop 4");
    assert_reward_close(&mut ids, 5, 0.0, "ids_simple prop 5");
}

#[test]
fn csg_reach_reward_infinity_pruning_and_zero_reward_cycle_trap() {
    // 1. Finite state with an `+inf` trap column that must be pruned by `strip_positive_infinity`:
    //    At s=0, minimizer (p2) has columns {b_trap, b_safe1, b_safe2}:
    //      - b_trap leads to s=2 (absorbing trap, value +inf) under a1.
    //      - On finite columns {b_safe1, b_safe2}, payoffs to reach s=1 are [[2, 0], [0, 2]] -> val = 1.0!
    //    Also tests `<<p2>> Rmin=? [F s=1]` (same game -> 1.0) and `<<p1>> Rmin=? [F s=1]` (+inf because
    //    p2 can play b_trap against a1, or even simpler: `<<p1>> Rmax=? [F s=2]` where s=2 is avoided -> +inf).
    {
        let model = r#"
            csg
            player p1 m1 endplayer
            player p2 m2 endplayer

            module m1
                s : [0..2] init 0;
                [a1, b_trap]  s=0 -> (s'=2);
                [a2, b_trap]  s=0 -> (s'=1);
                [a1, b_safe1] s=0 -> (s'=1);
                [a1, b_safe2] s=0 -> (s'=1);
                [a2, b_safe1] s=0 -> (s'=1);
                [a2, b_safe2] s=0 -> (s'=1);
                [done1] s>0 -> true;
            endmodule

            module m2
                [b_trap]  s=0 -> true;
                [b_safe1] s=0 -> true;
                [b_safe2] s=0 -> true;
                [done2]   s>0 -> true;
            endmodule

            rewards "r"
                [a1, b_safe1] s=0 : 2;
                [a1, b_safe2] s=0 : 0;
                [a2, b_safe1] s=0 : 0;
                [a2, b_safe2] s=0 : 2;
                [a2, b_trap]  s=0 : 0;
                [a1, b_trap]  s=0 : 0;
            endrewards
        "#;
        let prop_str = r#"
            <<p1>> R{"r"}max=? [ F s=1 ]
            <<p2>> R{"r"}min=? [ F s=1 ]
            <<p1>> R{"r"}max=? [ F s=2 ]
        "#;
        let mut ast = parse_csg(model).expect("parse inf pruning model");
        let (_, mut props) = parse_csg_props(prop_str).expect("parse inf pruning props");
        ast.properties.append(&mut props);
        let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse inf pruning model");
        let mut csg = build_symbolic_csg(ast, info);

        // b_trap column is [+inf, 0], strictly dominated for minimizer p2; finite subgame [[2,0],[0,2]] = 1.0.
        assert_reward_close(&mut csg, 1, 1.0, "inf column pruning Rmax");
        assert_reward_close(&mut csg, 2, 1.0, "inf column pruning Rmin");
        // For F s=2, p2 can play b_safe1 to enter s=1 (trap away from s=2) -> p1 maximizes -> +inf.
        assert_reward_inf(&mut csg, 3, "inf initial state");
    }

    // 2. Zero-reward cycle trap verifying Phase 1 R_gamma upper-bound VI:
    //    At s=0, minimizer (p1) can either self-loop (`loop`, reward 0) or exit to s=1 (`exit`,
    //    paying 2 against b1 or 6 against b2, wait — with 2 choices for p1 & p2:
    //      - (loop, b1) -> s=0, rew 0
    //      - (loop, b2) -> s=0, rew 0
    //      - (exit1, b1) -> s=1 (target), rew 4
    //      - (exit1, b2) -> s=1 (target), rew 2
    //      - (exit2, b1) -> s=1 (target), rew 2
    //      - (exit2, b2) -> s=1 (target), rew 4
    //    Naive VI starting from V_0 = 0 gets stuck at V(0) = 0 because `loop` gives 0 + V_0(0) = 0!
    //    With Phase 1 R_gamma, `loop` incurs gamma > 0 per step, forcing exit; Phase 2 converges
    //    monotonically down to the exact value 3.0!
    {
        let model = r#"
            csg
            player p1 m1 endplayer
            player p2 m2 endplayer

            module m1
                s : [0..1] init 0;
                [loop, b1]  s=0 -> (s'=0);
                [loop, b2]  s=0 -> (s'=0);
                [exit1, b1] s=0 -> (s'=1);
                [exit1, b2] s=0 -> (s'=1);
                [exit2, b1] s=0 -> (s'=1);
                [exit2, b2] s=0 -> (s'=1);
                [done1] s=1 -> true;
            endmodule

            module m2
                [b1] s=0 -> true;
                [b2] s=0 -> true;
                [done2] s=1 -> true;
            endmodule

            rewards "cost"
                [exit1, b1] s=0 : 4;
                [exit1, b2] s=0 : 2;
                [exit2, b1] s=0 : 2;
                [exit2, b2] s=0 : 4;
            endrewards
        "#;
        let prop_str = r#"
            <<p1>> R{"cost"}min=? [ F s=1 ]
            <<p2>> R{"cost"}max=? [ F s=1 ]
        "#;
        let mut ast = parse_csg(model).expect("parse zero-cycle model");
        let (_, mut props) = parse_csg_props(prop_str).expect("parse zero-cycle props");
        ast.properties.append(&mut props);
        let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse zero-cycle model");
        let mut csg = build_symbolic_csg(ast, info);

        assert_reward_close(&mut csg, 1, 3.0, "zero-reward cycle trap Rmin");
        assert_reward_close(&mut csg, 2, 3.0, "zero-reward cycle trap Rmax");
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
