use std::collections::HashMap;

use prismulti::analyze::analyse_mdp;
use prismulti::parser::{parse_mdp, parse_mdp_props};

fn parse_and_analyse_mdp_pair(model_path: &str, prop_path: &str, consts: &[(&str, &str)]) -> usize {
    let model_str = std::fs::read_to_string(model_path).expect("Failed to read model file");
    let mut ast = parse_mdp(&model_str).expect("Failed to parse MDP model");

    let prop_str = std::fs::read_to_string(prop_path).expect("Failed to read property file");
    let (mut prop_constants, mut properties) =
        parse_mdp_props(&prop_str).expect("Failed to parse MDP properties");

    ast.constants.append(&mut prop_constants);
    ast.properties.append(&mut properties);

    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let _info = analyse_mdp(&mut ast, &const_overrides).expect("Failed to analyze MDP model");

    ast.properties.len()
}

#[test]
fn test_parse_simple_mdp() {
    let count = parse_and_analyse_mdp_pair(
        "tests/mdp/simple_mdp.prism",
        "tests/mdp/simple_mdp.prop",
        &[],
    );
    assert!(count > 0);
}

#[test]
fn test_parse_robot_mdp() {
    let count = parse_and_analyse_mdp_pair("tests/mdp/robot.prism", "tests/mdp/robot.prop", &[]);
    assert_eq!(count, 1);
}

#[test]
fn test_parse_tier1_official_prism_mdp_tests() {
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/pctl_until.prism",
            "tests/mdp/pctl_until.prop",
            &[]
        ),
        8
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/mdp_lp_precomp.prism",
            "tests/mdp/mdp_lp_precomp.prop",
            &[],
        ),
        2
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/mdp_ii_accuracy.prism",
            "tests/mdp/mdp_ii_accuracy.prop",
            &[],
        ),
        1
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/safety_fig9.prism",
            "tests/mdp/safety_fig9.prop",
            &[],
        ),
        2
    );
}

#[test]
fn test_parse_tier2_official_prism_mdp_examples() {
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/leader_async3.prism",
            "tests/mdp/leader_async.prop",
            &[("K", "5")],
        ),
        3
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/firewire_abst.prism",
            "tests/mdp/firewire_abst.prop",
            &[("delay", "3"), ("fast", "0.5")],
        ),
        1
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/firewire_deadline.prism",
            "tests/mdp/firewire_deadline.prop",
            &[("delay", "3"), ("fast", "0.5"), ("deadline", "50")],
        ),
        1
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/phil_nofair3.prism",
            "tests/mdp/phil_nofair.prop",
            &[("K", "5")],
        ),
        4
    );
    assert_eq!(
        parse_and_analyse_mdp_pair(
            "tests/mdp/consensus_coin2.prism",
            "tests/mdp/consensus_coin.prop",
            &[("K", "2"), ("k", "10")],
        ),
        6
    );
}
