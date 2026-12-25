use std::collections::HashMap;
use std::fs;

use prismulti::analyze::analyse_csg;
use prismulti::constr_symbolic::build_symbolic_csg;
use prismulti::dd_manager::dd;
use prismulti::parser::parse_csg;
use prismulti::symbolic_csg::SymbolicCSG;
use prismulti::{protected_add, protected_bdd};

fn build_csg(path: &str, consts: &[(&str, &str)]) -> SymbolicCSG {
    let src = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let mut ast = parse_csg(&src).unwrap_or_else(|e| panic!("parse {path}: {e}"));
    let overrides: HashMap<String, String> = consts
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let info = analyse_csg(&mut ast, &overrides).unwrap_or_else(|e| panic!("analyse {path}: {e}"));
    build_symbolic_csg(ast, info)
}

/// Verifies core structural and probabilistic invariants of a constructed [`SymbolicCSG`]:
/// 1. State DD variables are strictly above all action DD variables (required by `hybridVal`).
/// 2. Deadlock freedom: `Exists Act. Avail == reachable`.
/// 3. Rectangularity: `Avail(s, a_1, ..., a_n) == AND_p (Exists_{q != p} Avail)`.
/// 4. Stochasticity: `sum_{s'} T(s, a, s') == 1.0` on `Avail` and `0.0` outside `Avail`.
fn assert_csg_invariants(csg: &SymbolicCSG, context: &str) {
    // 1. Variable ordering: all (curr, next) state vars strictly above all action vars.
    if let (Some(&max_state), Some(&min_act)) = (
        csg.state()
            .curr_var_indices
            .iter()
            .chain(csg.state().next_var_indices.iter())
            .max(),
        csg.all_act_var_indices.first(),
    ) {
        assert!(
            max_state < min_act,
            "{context}: state var {max_state} must be strictly below action var {min_act}"
        );
    }

    let reachable = csg.get_reachable_bdd();
    let avail = csg.get_avail();

    // 2. Deadlock freedom: Exists Act. Avail == reachable.
    protected_bdd!(
        has_action,
        dd::bdd_exists_abstract(avail, csg.all_act_var_set())
    );
    assert_eq!(
        has_action.get(),
        reachable,
        "{context}: CSG is not deadlock-free (Exists Act. Avail != reachable)"
    );

    // 3. Rectangularity: Avail(s, a) == AND_p (Exists_{q != p} Avail(s, a)).
    protected_bdd!(rect_product, dd::bdd_one());
    protected_bdd!(player_avail);
    for p in 0..csg.info.num_players() {
        let mut other_vars = Vec::new();
        for (q, q_vars) in csg.player_act_var_indices.iter().enumerate() {
            if q != p {
                other_vars.extend_from_slice(q_vars);
            }
        }
        let other_set = if other_vars.is_empty() {
            dd::var_set_empty()
        } else {
            dd::var_set_from_indices(&other_vars)
        };
        player_avail.replace(dd::bdd_exists_abstract(avail, other_set));
        rect_product.set(dd::bdd_and(rect_product.get(), player_avail.get()));
    }
    assert_eq!(
        rect_product.get(),
        avail,
        "{context}: Avail(s, a) is not rectangular across players"
    );

    // 4. Stochasticity: sum_{s'} T(s, a, s') == 1.0 on Avail, 0.0 elsewhere.
    protected_add!(
        row_sums,
        dd::add_sum_abstract(csg.transitions(), csg.state().next_var_set())
    );
    protected_add!(expected_sums, dd::bdd_to_add(avail));
    assert!(
        dd::add_equal_sup_norm(row_sums.get(), expected_sums.get(), 10.0 * dd::epsilon()),
        "{context}: transition probabilities do not sum to 1.0 on Avail (or 0.0 outside)"
    );

    // 5. Reward masking & finiteness: state rewards masked to `reachable`,
    //    transition rewards masked to `Avail`, and all leaves finite.
    assert_eq!(
        csg.num_reward_structs(),
        csg.ast.rewards.len(),
        "{context}: reward structure count mismatch"
    );
    for idx in 0..csg.num_reward_structs() {
        let sr = csg.state_rewards(idx);
        let tr = csg.trans_rewards(idx);
        protected_add!(sr_masked, dd::add_mask(sr, reachable));
        protected_add!(tr_masked, dd::add_mask(tr, avail));
        assert_eq!(
            sr,
            sr_masked.get(),
            "{context}: state reward #{idx} has non-zero entries outside reachable states"
        );
        assert_eq!(
            tr,
            tr_masked.get(),
            "{context}: transition reward #{idx} has non-zero entries outside Avail"
        );
        assert!(
            !dd::add_leaf_stats(sr).has_non_finite,
            "{context}: state reward #{idx} has non-finite leaf"
        );
        assert!(
            !dd::add_leaf_stats(tr).has_non_finite,
            "{context}: transition reward #{idx} has non-finite leaf"
        );
    }
}

#[test]
fn csg_unit_models_construction_invariants() {
    let unit_models = [
        ("tests/csg/csg_single_player.prism", 2u64),
        ("tests/csg/csg_single_player_idle_act.prism", 2u64),
        ("tests/csg/csg_single_player_2_modules.prism", 2u64),
        ("tests/csg/csg_single_player_non_controlled.prism", 6u64),
        // Primed RHS `(u'=s')` keeps `u == s`, so only (0,0) and (1,1) are reachable.
        ("tests/csg/csg_single_player_primed_expr.prism", 2u64),
        ("tests/csg/csg_two_with_dependant.prism", 4u64),
        // `emax = 10`: 1 (10,10) + 10*3 (e1<10,10) + 10*3 (10,e2<10) + 100*5 (e1<10,e2<10) = 561.
        ("tests/csg/csg_mac.prism", 561u64),
        ("tests/csg/rps2.prism", 4u64),
    ];

    for (path, expected_states) in unit_models {
        let csg = build_csg(path, &[]);
        assert_csg_invariants(&csg, path);
        assert_eq!(
            csg.reachable_state_count(),
            expected_states,
            "{path}: unexpected reachable state count"
        );
    }
}

#[test]
fn csg_jamming4_construction_and_thesis_state_count() {
    {
        let small = build_csg("tests/csg/jamming4.prism", &[("slots", "2")]);
        assert_csg_invariants(&small, "jamming4(slots=2)");
        assert!(small.reachable_state_count() > 0);
    }

    // Thesis Table 5.2 reference: jamming4 with slots=25 has 5965 reachable states.
    {
        let large = build_csg("tests/csg/jamming4.prism", &[("slots", "25")]);
        assert_csg_invariants(&large, "jamming4(slots=25)");
        assert_eq!(large.reachable_state_count(), 5965);
    }
}

#[test]
fn csg_robot_coordination2_construction_and_thesis_state_count() {
    {
        let small = build_csg(
            "tests/csg/robot_coordination2.prism",
            &[("l", "2"), ("q", "0.1")],
        );
        assert_csg_invariants(&small, "robot_coordination2(l=2)");
        // Reachable states on an l x l grid: 1 initial state + (l^2 - 1)^2 = 1 + 9 = 10.
        assert_eq!(small.reachable_state_count(), 10);
    }

    // Thesis Table 5.2 reference: robot_coordination2 with l=10, q=0.1 has 9802 reachable states.
    {
        let large = build_csg(
            "tests/csg/robot_coordination2.prism",
            &[("l", "10"), ("q", "0.1")],
        );
        assert_csg_invariants(&large, "robot_coordination2(l=10)");
        assert_eq!(large.reachable_state_count(), 9802);
    }
}

#[test]
fn csg_aloha_ids_power_control_and_public_good_construction() {
    {
        let aloha3 = build_csg(
            "tests/csg/aloha_backoff3.prism",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        assert_csg_invariants(&aloha3, "aloha_backoff3(bcmax=2,D=2)");
        assert!(aloha3.reachable_state_count() > 100);
    }

    {
        let ids = build_csg("tests/csg/ids_simple.prism", &[("rounds", "2"), ("K", "1")]);
        assert_csg_invariants(&ids, "ids_simple(rounds=2,K=1)");
        assert_eq!(ids.reachable_state_count(), 5);
    }

    {
        let power = build_csg(
            "tests/csg/power_control2.prism",
            &[("powmax", "2"), ("emax", "2"), ("fail", "0.1")],
        );
        assert_csg_invariants(&power, "power_control2(powmax=2,emax=2)");
        assert!(power.reachable_state_count() > 0);
    }

    {
        let pgg = build_csg(
            "tests/csg/public_good_game2.prism",
            &[("kmax", "2"), ("emax", "3"), ("einit", "3"), ("f", "1.5")],
        );
        assert_csg_invariants(&pgg, "public_good_game2(kmax=2,emax=3)");
        assert!(pgg.reachable_state_count() > 0);
    }
}

#[test]
fn csg_reward_construction_leaf_bounds() {
    // 1. csg_rock_paper_scissors: utility1 has state reward {0,1} & trans reward {0,1};
    //    utility2 has state reward {0} & trans reward {0,1}.
    {
        let csg = build_csg("tests/csg/csg_rock_paper_scissors.prism", &[]);
        assert_csg_invariants(&csg, "csg_rock_paper_scissors");
        assert_eq!(csg.num_reward_structs(), 2);
        let sr0 = dd::add_leaf_stats(csg.state_rewards(0));
        let tr0 = dd::add_leaf_stats(csg.trans_rewards(0));
        assert_eq!((sr0.min, sr0.max), (0.0, 1.0));
        assert_eq!((tr0.min, tr0.max), (0.0, 1.0));
        let sr1 = dd::add_leaf_stats(csg.state_rewards(1));
        let tr1 = dd::add_leaf_stats(csg.trans_rewards(1));
        assert_eq!((sr1.min, sr1.max), (0.0, 0.0));
        assert_eq!((tr1.min, tr1.max), (0.0, 1.0));
    }

    // 2. rps2: signed negative/positive transition rewards in [-1, 1].
    {
        let csg = build_csg("tests/csg/rps2.prism", &[]);
        assert_csg_invariants(&csg, "rps2");
        let tr0 = dd::add_leaf_stats(csg.trans_rewards(0));
        assert_eq!((tr0.min, tr0.max), (-1.0, 1.0));
    }

    // 3. ids_simple: labeled transition rewards in [0, 2], zero state rewards.
    {
        let csg = build_csg("tests/csg/ids_simple.prism", &[("rounds", "4"), ("K", "4")]);
        assert_csg_invariants(&csg, "ids_simple");
        assert_eq!(csg.num_reward_structs(), 2);
        let sr0 = dd::add_leaf_stats(csg.state_rewards(0));
        let tr0 = dd::add_leaf_stats(csg.trans_rewards(0));
        assert_eq!((sr0.min, sr0.max), (0.0, 0.0));
        assert_eq!((tr0.min, tr0.max), (0.0, 2.0));
    }

    // 4. robot_coordination2: unlabeled `[]` transition rewards {0, 1, 10}.
    {
        let csg = build_csg(
            "tests/csg/robot_coordination2.prism",
            &[("l", "3"), ("q", "0.1")],
        );
        assert_csg_invariants(&csg, "robot_coordination2");
        assert_eq!(csg.num_reward_structs(), 2);
        let tr0 = dd::add_leaf_stats(csg.trans_rewards(0));
        assert_eq!((tr0.min, tr0.max), (0.0, 10.0));
    }

    // 5. aloha_backoff3: state reward `tick : 1` -> {0, 1}, zero trans rewards.
    {
        let csg = build_csg(
            "tests/csg/aloha_backoff3.prism",
            &[("bcmax", "2"), ("D", "2"), ("q", "0.8")],
        );
        assert_csg_invariants(&csg, "aloha_backoff3");
        assert_eq!(csg.num_reward_structs(), 1);
        let sr0 = dd::add_leaf_stats(csg.state_rewards(0));
        let tr0 = dd::add_leaf_stats(csg.trans_rewards(0));
        assert_eq!((sr0.min, sr0.max), (0.0, 1.0));
        assert_eq!((tr0.min, tr0.max), (0.0, 0.0));
    }
}
