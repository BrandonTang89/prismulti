use std::collections::HashMap;

use anyhow::Result;
use prismulti::analyze::analyse_mdp;
use prismulti::constr_symbolic::build_symbolic_mdp;
use prismulti::dd_manager::dd;
use prismulti::parser::parse_mdp;
use prismulti::symbolic_mdp::SymbolicMDP;
use prismulti::{protected_add, protected_bdd};

fn construct_symbolic_mdp(
    model_str: &str,
    const_overrides: &HashMap<String, String>,
) -> Result<SymbolicMDP> {
    let mut ast = parse_mdp(model_str)?;
    let info = analyse_mdp(&mut ast, const_overrides)?;
    Ok(build_symbolic_mdp(ast, info))
}

/// Symbolically verifies that for every valid `(s, a)` in `valid_choices`,
/// `sum_{s'} T(s, a, s') == 1.0`, and for every invalid `(s, a)`, the sum is `0.0`.
fn assert_valid_mdp_distributions(mdp: &SymbolicMDP) {
    protected_add!(
        row_sums,
        dd::add_sum_abstract(mdp.transitions.get(), mdp.state.next_var_set.get())
    );
    protected_add!(expected_sums, dd::bdd_to_add(mdp.get_valid_choices()));
    assert!(
        dd::add_equal_sup_norm(row_sums.get(), expected_sums.get(), dd::epsilon()),
        "MDP transition row sums must equal 1.0 on valid_choices and 0.0 elsewhere; got terminals {:?}",
        dd::terminal_values(row_sums.get())
    );
}

#[test]
fn mdp_robot_constr() {
    let model_str =
        std::fs::read_to_string("tests/mdp/robot.prism").expect("Failed to read robot.prism");
    let mdp = construct_symbolic_mdp(&model_str, &HashMap::new())
        .expect("Failed to construct symbolic MDP");

    // 5 explicit actions (max 3 cmds for `east`), 0 async modules -> sel=3, local=2, nd=5.
    assert_eq!(mdp.nd_sel_var_indices.len(), 3);
    assert_eq!(mdp.nd_local_var_indices.len(), 2);
    assert_eq!(mdp.nd_variable_count(), 5);

    // Nondeterministic variables must sit above all state variables.
    let max_nd_var = *mdp.nd_var_indices.iter().max().unwrap();
    let min_curr_var = *mdp.state.curr_var_indices.iter().min().unwrap();
    assert!(max_nd_var < min_curr_var);

    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(mdp.reachable_state_count(), 6);
    assert_eq!(mdp.valid_choice_count(), 10);
    assert_eq!(stats.minterms, 16);

    assert_valid_mdp_distributions(&mdp);
}

#[test]
fn mdp_simple_mdp_constr() {
    let model_str = std::fs::read_to_string("tests/mdp/simple_mdp.prism")
        .expect("Failed to read simple_mdp.prism");
    let mdp = construct_symbolic_mdp(&model_str, &HashMap::new())
        .expect("Failed to construct symbolic MDP");

    // 0 explicit actions, 1 async module with 12 commands -> sel=0, local=4, nd=4.
    assert_eq!(mdp.nd_sel_var_indices.len(), 0);
    assert_eq!(mdp.nd_local_var_indices.len(), 4);
    assert_eq!(mdp.nd_variable_count(), 4);

    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(mdp.reachable_state_count(), 10);
    assert_eq!(mdp.valid_choice_count(), 15);
    assert_eq!(stats.minterms, 20);

    assert_valid_mdp_distributions(&mdp);
}

#[test]
fn mdp_sync_cartesian_product_and_renamed_actions() {
    let model = r#"
mdp

module m1
    x1 : [0..1] init 0;

    [sync] x1=0 -> 0.2 : (x1'=0) + 0.8 : (x1'=1);
    [sync] x1=0 -> 1.0 : (x1'=1);
    [a1] x1=1 -> (x1'=0);
    [] x1=1 -> (x1'=1);
endmodule

module m2 = m1 [ x1=x2, a1=a2 ] endmodule
"#;

    let mdp = construct_symbolic_mdp(model, &HashMap::new()).expect("Failed to construct MDP");

    // Action groups: explicit (`sync`, `a1`, `a2`) + async (`m1`, `m2`) = 5 -> sel=3.
    // Local bits: `sync` has 2 cmds in m1 (1 bit) + 2 cmds in m2 (1 bit) = 2 bits;
    // all other groups have 1 cmd (0 bits) -> local=2, nd=5.
    assert_eq!(mdp.nd_sel_var_indices.len(), 3);
    assert_eq!(mdp.nd_local_var_indices.len(), 2);
    assert_eq!(mdp.nd_variable_count(), 5);

    // Reachable states:
    // (0,0): 4 `sync` Cartesian-product choices -> reaches (0,0), (0,1), (1,0), (1,1).
    // (0,1): `sync` disabled (m2 guard x2=0 false), `a2` enabled (1), async m2 enabled (1) -> 2 choices.
    // (1,0): `sync` disabled (m1 guard x1=0 false), `a1` enabled (1), async m1 enabled (1) -> 2 choices.
    // (1,1): `sync` disabled, `a1` (1), `a2` (1), async m1 (1), async m2 (1) -> 4 choices.
    // Total valid choices = 4 + 2 + 2 + 4 = 12.
    assert_eq!(mdp.reachable_state_count(), 4);
    assert_eq!(mdp.valid_choice_count(), 12);

    // Transition minterms from (0,0) across the 4 `sync` combinations:
    //   (cmd0, cmd0): 2 * 2 = 4 targets (probs 0.04, 0.16, 0.16, 0.64)
    //   (cmd0, cmd1): 2 * 1 = 2 targets (probs 0.2, 0.8)
    //   (cmd1, cmd0): 1 * 2 = 2 targets (probs 0.2, 0.8)
    //   (cmd1, cmd1): 1 * 1 = 1 target  (prob 1.0)
    // Plus 2 + 2 + 4 = 8 deterministic transitions from (0,1), (1,0), (1,1) -> 17 total minterms.
    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(stats.minterms, 17);

    // Check product probability 0.2 * 0.2 = 0.04 and 0.8 * 0.8 = 0.64 appear as terminals.
    let terminals = dd::terminal_values(mdp.transitions.get());
    assert!(
        terminals.iter().any(|&v| (v - 0.04).abs() < 1e-12),
        "expected product probability 0.04 in terminals {:?}",
        terminals
    );
    assert!(
        terminals.iter().any(|&v| (v - 0.64).abs() < 1e-12),
        "expected product probability 0.64 in terminals {:?}",
        terminals
    );

    assert_valid_mdp_distributions(&mdp);
}

#[test]
fn mdp_dead_end_adds_single_canonical_self_loop() {
    let model = r#"
mdp

module m
    s : [0..2] init 0;

    [a] s=0 -> 0.5 : (s'=1) + 0.5 : (s'=2);
    [b] s=0 -> 1.0 : (s'=1);
    [a] s=1 -> 1.0 : (s'=0);
    // s=2 has no enabled commands (dead-end state)
endmodule
"#;

    let mdp = construct_symbolic_mdp(model, &HashMap::new()).expect("Failed to construct MDP");

    // 2 explicit actions (`a`: 2 cmds, `b`: 1 cmd) -> sel=1, local=1, nd=2.
    assert_eq!(mdp.nd_variable_count(), 2);

    // Reachable states: s=0, s=1, s=2 (3 states).
    // Valid choices: s=0 has 2, s=1 has 1, s=2 gets EXACTLY 1 canonical self-loop -> 4 total.
    assert_eq!(mdp.reachable_state_count(), 3);
    assert_eq!(mdp.valid_choice_count(), 4);

    // Minterms: s=0 ([a]: 2, [b]: 1) + s=1 ([a]: 1) + s=2 (self-loop: 1) = 5.
    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(stats.minterms, 5);

    // Verify s=2's choice is strictly at nd_zero.
    protected_bdd!(
        nd_zero,
        dd::encode_zero_bdd(&mdp.state.mgr, &mdp.nd_var_indices)
    );
    protected_bdd!(
        s2_bdd,
        dd::encode_index_bdd(&mdp.state.mgr, &mdp.state.curr_name_to_indices["s"], 2)
    );
    protected_bdd!(
        s2_choices,
        dd::bdd_and(mdp.get_valid_choices(), s2_bdd.get())
    );
    protected_bdd!(expected_s2_choice, dd::bdd_and(s2_bdd.get(), nd_zero.get()));
    assert_eq!(s2_choices.get(), expected_s2_choice.get());

    assert_valid_mdp_distributions(&mdp);
}

#[test]
fn mdp_zero_nd_bits_degenerate_model() {
    let model = r#"
mdp

module m
    s : [0..1] init 0;
    [] s=0 -> 0.25 : (s'=0) + 0.75 : (s'=1);
    // s=1 is a dead-end state
endmodule
"#;

    let mdp = construct_symbolic_mdp(model, &HashMap::new()).expect("Failed to construct MDP");

    // 0 explicit actions, 1 async module with 1 command -> sel=0, local=0, nd=0.
    assert_eq!(mdp.nd_variable_count(), 0);
    assert_eq!(mdp.reachable_state_count(), 2);
    assert_eq!(mdp.valid_choice_count(), 2);

    // s=0 has 2 transitions, s=1 gets 1 dead-end self-loop -> 3 minterms.
    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(stats.minterms, 3);

    assert_valid_mdp_distributions(&mdp);
}

fn assert_file_mdp_construction(
    model_path: &str,
    consts: &[(&str, &str)],
    expected_states: u64,
    expected_choices: u64,
    expected_minterms: u64,
) {
    let model_str = std::fs::read_to_string(model_path).expect("Failed to read MDP model file");
    let const_overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mdp = construct_symbolic_mdp(&model_str, &const_overrides)
        .expect("Failed to construct symbolic MDP");

    assert_eq!(
        mdp.reachable_state_count(),
        expected_states,
        "{model_path}: reachable states mismatch"
    );
    assert_eq!(
        mdp.valid_choice_count(),
        expected_choices,
        "{model_path}: valid choices mismatch"
    );

    let stats = dd::add_stats(mdp.transitions.get(), mdp.total_variable_count());
    assert_eq!(
        stats.minterms, expected_minterms,
        "{model_path}: transition minterms mismatch"
    );

    assert_valid_mdp_distributions(&mdp);
}

#[test]
fn mdp_tier1_official_prism_tests_constr() {
    assert_file_mdp_construction("tests/mdp/pctl_until.prism", &[], 5, 6, 8);
    assert_file_mdp_construction("tests/mdp/mdp_lp_precomp.prism", &[], 2, 3, 3);
    assert_file_mdp_construction("tests/mdp/mdp_ii_accuracy.prism", &[], 5, 6, 8);
    assert_file_mdp_construction("tests/mdp/safety_fig9.prism", &[], 6, 6, 7);
}

#[test]
fn mdp_tier2_leader_async3_constr() {
    // Matches PRISM's published `leader_async` (N=3): 364 states, 654 transitions.
    assert_file_mdp_construction("tests/mdp/leader_async3.prism", &[], 364, 573, 654);
}

#[test]
fn mdp_tier2_firewire_abst_constr() {
    // Matches PRISM's published `firewire/abst` (delay=3): 611 states, 718 transitions.
    assert_file_mdp_construction(
        "tests/mdp/firewire_abst.prism",
        &[("delay", "3"), ("fast", "0.5")],
        611,
        694,
        718,
    );
}

#[test]
fn mdp_tier2_firewire_deadline_constr() {
    assert_file_mdp_construction(
        "tests/mdp/firewire_deadline.prism",
        &[("delay", "3"), ("fast", "0.5"), ("deadline", "50")],
        1424,
        1526,
        1574,
    );
}

#[test]
fn mdp_tier2_phil_nofair3_constr() {
    // Matches PRISM's published `phil-nofair3`: 956 states, 3048 transitions.
    assert_file_mdp_construction("tests/mdp/phil_nofair3.prism", &[], 956, 2694, 3048);
}

#[test]
fn mdp_tier2_consensus_coin2_constr() {
    // Matches PRISM's published `consensus.2` (N=2, K=2): 272 states, 492 transitions.
    assert_file_mdp_construction(
        "tests/mdp/consensus_coin2.prism",
        &[("K", "2")],
        272,
        400,
        492,
    );
}
