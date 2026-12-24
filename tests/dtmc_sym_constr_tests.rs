use anyhow::Result;
use prismulti::analyze::analyse_dtmc;
use prismulti::constr_symbolic::build_symbolic_dtmc;
use prismulti::dd_manager::dd;
use prismulti::parser::parse_dtmc;
use prismulti::protected_add;
use prismulti::symbolic_dtmc::SymbolicDTMC;
use std::collections::HashMap;

fn read_model_file(path: &str) -> Result<String> {
    let model_str = std::fs::read_to_string(path)?;
    Ok(model_str)
}

fn construct_symbolic_dtmc(
    model_str: &str,
    const_overrides: &HashMap<String, String>,
) -> Result<SymbolicDTMC> {
    let mut ast = parse_dtmc(model_str)?;
    let info = analyse_dtmc(&mut ast, const_overrides)?;
    let symbolic_dtmc = build_symbolic_dtmc(ast, info);
    Ok(symbolic_dtmc)
}

/// Symbolically verifies that for every reachable state `s`,
/// `sum_{s'} P(s, s') == 1.0`, and for every unreachable state, the sum is `0.0`.
fn assert_valid_dtmc_distributions(dtmc: &SymbolicDTMC) {
    protected_add!(
        row_sums,
        dd::add_sum_abstract(dtmc.transitions.get(), dtmc.state.next_var_set.get())
    );
    protected_add!(expected_sums, dd::bdd_to_add(dtmc.get_reachable_bdd()));
    assert!(
        dd::add_equal_sup_norm(row_sums.get(), expected_sums.get(), dd::epsilon()),
        "DTMC transition row sums must equal 1.0 on reachable states and 0.0 elsewhere; got terminals {:?}",
        dd::terminal_values(row_sums.get())
    );
}

fn test_construction(
    model_path: &str,
    const_overrides: &HashMap<String, String>,
    expected_node_count: usize,
    expected_terminal_count: usize,
    expected_minterms: u64,
    expected_reachable_states: u64,
) {
    let model_str = read_model_file(model_path).expect("Failed to read model file");

    let symbolic_dtmc = construct_symbolic_dtmc(&model_str, const_overrides)
        .expect("Failed to construct symbolic DTMC");
    let stats = dd::add_stats(
        symbolic_dtmc.transitions.get(),
        symbolic_dtmc.total_variable_count() as u32,
    );

    assert_eq!(
        stats.node_count, expected_node_count,
        "Expected {} nodes in transition ADD, got {}",
        expected_node_count, stats.node_count
    );

    assert_eq!(
        stats.terminal_count, expected_terminal_count,
        "Expected {} terminals in transition ADD, got {}",
        expected_terminal_count, stats.terminal_count
    );

    assert_eq!(
        stats.minterms, expected_minterms,
        "Expected {} minterms in transition ADD, got {}",
        expected_minterms, stats.minterms
    );

    let num_reachable = symbolic_dtmc.reachable_state_count();
    assert_eq!(
        num_reachable, expected_reachable_states,
        "Expected {} reachable states, got {}",
        expected_reachable_states, num_reachable
    );

    assert_valid_dtmc_distributions(&symbolic_dtmc);
}

#[test]
fn dtmc_simple_constr() {
    // regression test
    let const_overrides = HashMap::new();
    test_construction("tests/dtmc/simple_dtmc.prism", &const_overrides, 9, 2, 6, 3);
}

#[test]
fn dtmc_knuth_die_constr() {
    // regression + prism comparison test
    let const_overrides = HashMap::new();
    test_construction(
        "tests/dtmc/knuth_die.prism",
        &const_overrides,
        65,
        3,
        20,
        13,
    );
}

#[test]
fn dtmc_knuth_two_dice_constr() {
    // regression + prism comparison test
    let const_overrides = HashMap::new();
    test_construction(
        "tests/dtmc/knuth_two_dice.prism",
        &const_overrides,
        274,
        3,
        79,
        45,
    );
}

#[test]
fn dtmc_brp_constr() {
    let mut const_overrides = HashMap::new();
    const_overrides.insert("N".to_string(), "1".to_string());
    const_overrides.insert("MAX".to_string(), "2".to_string());

    // prism comparison test for: -const N=1,MAX=2 -mtbdd
    // We match PRISM's reachable states and transition minterms; DD node count is implementation-dependent.
    test_construction("tests/dtmc/brp.prism", &const_overrides, 320, 4, 23, 20);
}

#[test]
fn dtmc_herman3_constr() {
    // regression + prism comparison test
    let const_overrides = HashMap::new();
    test_construction("tests/dtmc/herman3.prism", &const_overrides, 24, 3, 28, 8);
}

#[test]
fn dtmc_leader3_2_constr() {
    // regression + prism comparison test
    let const_overrides = HashMap::new();
    test_construction(
        "tests/dtmc/leader3_2.prism",
        &const_overrides,
        408,
        3,
        33,
        26,
    );
}

#[test]
fn dtmc_simple2_constr() {
    // regression + prism comparison test
    let const_overrides = HashMap::new();
    test_construction(
        "tests/dtmc/simple2_dtmc.prism",
        &const_overrides,
        26,
        4,
        9,
        6,
    );
}

fn assert_file_dtmc_construction(
    model_path: &str,
    consts: &[(&str, &str)],
    expected_states: u64,
    expected_minterms: Option<u64>,
) {
    let model_str = read_model_file(model_path).expect("Failed to read DTMC model file");
    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let dtmc = construct_symbolic_dtmc(&model_str, &const_overrides)
        .expect("Failed to construct symbolic DTMC");

    assert_eq!(
        dtmc.reachable_state_count(),
        expected_states,
        "{model_path}: reachable states mismatch"
    );

    let stats = dd::add_stats(dtmc.transitions.get(), dtmc.total_variable_count());
    if let Some(expected) = expected_minterms {
        assert_eq!(
            stats.minterms, expected,
            "{model_path}: transition minterms mismatch"
        );
    }

    assert_valid_dtmc_distributions(&dtmc);
}

#[test]
fn dtmc_tier1_official_prism_tests_constr() {
    // `pctl_until.prism`: s=4 is unreachable -> 4 reachable states, 5 transitions.
    assert_file_dtmc_construction("tests/dtmc/pctl_until.prism", &[], 4, Some(5));
    // `bounded_reach_1.prism`: linear chain 0..4 -> 5 states, 5 transitions.
    assert_file_dtmc_construction("tests/dtmc/bounded_reach_1.prism", &[], 5, Some(5));
    // `bounded_reach_2.prism`: (6,1) & (7,1) unreachable -> 14 states, 26 transitions.
    assert_file_dtmc_construction("tests/dtmc/bounded_reach_2.prism", &[], 14, Some(26));
}

#[test]
fn dtmc_tier2_leader4_4_constr() {
    // Matches PRISM's published `leader_sync4_4`: 812 states, 1067 transitions.
    assert_file_dtmc_construction("tests/dtmc/leader4_4.prism", &[], 812, Some(1067));
}

#[test]
fn dtmc_tier2_crowds_constr() {
    // Matches PRISM's published `crowds` (TotalRuns=3, CrowdSize=5): 1198 states.
    assert_file_dtmc_construction(
        "tests/dtmc/crowds.prism",
        &[("TotalRuns", "3"), ("CrowdSize", "5")],
        1198,
        None,
    );
}

#[test]
fn dtmc_concurrent_actions_uniform_normalization() {
    let model = r#"
dtmc

module m1
    x : [0..2] init 0;
    [a] x=0 -> (x'=1);
    []  x=0 -> (x'=2);
    []  x=1 -> (x'=1);
    []  x=2 -> (x'=2);
endmodule

module m2
    y : [0..1] init 0;
    [b] y=0 -> (y'=1);
    []  y=1 -> (y'=1);
endmodule
"#;

    let dtmc =
        construct_symbolic_dtmc(model, &HashMap::new()).expect("Failed to construct symbolic DTMC");

    // At (0,0): 3 actions enabled ([a], async m1, [b]) -> 1/3 each.
    // At (1,0) and (2,0): 2 actions enabled (async m1 self-loop, [b]) -> 1/2 each.
    // At (0,1): 3 actions enabled ([a], async m1, async m2 self-loop) -> 1/3 each.
    // At (1,1) and (2,1): 2 actions enabled (both self-loops) -> merged into 1.0 self-loop.
    assert_eq!(dtmc.reachable_state_count(), 6);
    assert_valid_dtmc_distributions(&dtmc);

    let terminals = dd::terminal_values(dtmc.transitions.get());
    assert!(
        terminals.iter().any(|&v| (v - (1.0 / 3.0)).abs() < 1e-12),
        "expected uniform 1/3 probability in terminals {:?}",
        terminals
    );
    assert!(
        terminals.iter().any(|&v| (v - 0.5).abs() < 1e-12),
        "expected uniform 1/2 probability in terminals {:?}",
        terminals
    );
}

#[test]
fn dtmc_dead_end_adds_self_loop_and_filters_unreachable() {
    let model = r#"
dtmc

module m
    s : [0..3] init 0;
    [] s=0 -> 0.25 : (s'=1) + 0.75 : (s'=2);
    [] s=1 -> 1.0 : (s'=0);
    // s=2 is a reachable dead-end state; s=3 is unreachable.
    [] s=3 -> 1.0 : (s'=3);
endmodule
"#;

    let dtmc =
        construct_symbolic_dtmc(model, &HashMap::new()).expect("Failed to construct symbolic DTMC");

    // Reachable: {0, 1, 2} (s=3 filtered out).
    // Transitions: s=0 (2) + s=1 (1) + s=2 (1 added dead-end self-loop) = 4 minterms.
    assert_eq!(dtmc.reachable_state_count(), 3);
    let stats = dd::add_stats(dtmc.transitions.get(), dtmc.total_variable_count());
    assert_eq!(stats.minterms, 4);

    // transitions_01 must also include the 4 transitions (including s=2's self-loop).
    let t01_minterms =
        dd::bdd_count_minterms(dtmc.get_transitions_01(), dtmc.total_variable_count());
    assert_eq!(t01_minterms, 4);

    assert_valid_dtmc_distributions(&dtmc);
}
