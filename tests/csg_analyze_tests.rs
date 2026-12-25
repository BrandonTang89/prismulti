use std::collections::HashMap;
use std::fs;

use prismulti::analyze::analyse_csg;
use prismulti::ast::{CSGProperty, Coalition, RewardStructRef};
use prismulti::parser::{parse_csg, parse_csg_props};

fn overrides(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn analyses_aloha_backoff3_formula_expansion_before_module_renaming() {
    let model_str = fs::read_to_string("tests/csg/aloha_backoff3.prism").expect("read aloha3");
    let prop_str = fs::read_to_string("tests/csg/aloha_backoff3.prop").expect("read aloha3 prop");

    let mut ast = parse_csg(&model_str).expect("parse aloha3");
    let (mut p_consts, mut props) = parse_csg_props(&prop_str).expect("parse aloha3 prop");
    ast.constants.append(&mut p_consts);
    ast.properties.append(&mut props);

    let info = analyse_csg(
        &mut ast,
        &overrides(&[("bcmax", "2"), ("D", "2"), ("q", "0.8")]),
    )
    .expect("analyse aloha3");

    assert_eq!(info.player_names, vec!["usr1", "usr2", "usr3"]);
    assert_eq!(info.non_player_modules, vec!["timer"]);
    assert_eq!(info.var_bounds["bc1"], (0, 3)); // M = pow(2, 2) - 1 = 3
    assert_eq!(info.var_bounds["bc2"], (0, 3));
    assert_eq!(info.var_bounds["bc3"], (0, 3));
    assert_eq!(info.var_bounds["t"], (0, 3)); // D + 1 = 3

    // Verify player action sets are completely disjoint and renamed cleanly.
    assert_eq!(
        info.player_actions[0],
        vec!["wait1", "trans1", "try1", "sbc1", "boff1"]
    );
    assert_eq!(
        info.player_actions[1],
        vec!["wait2", "trans2", "try2", "sbc2", "boff2"]
    );
    assert_eq!(
        info.player_actions[2],
        vec!["wait3", "trans3", "try3", "sbc3", "boff3"]
    );

    // Check resolved coalitions on zero-sum probability properties (#3 and #4).
    match &ast.properties[2] {
        CSGProperty::MaxProbQuery { coalition, .. } => {
            assert_eq!(coalition, &Coalition::Resolved(vec![0]));
        }
        other => panic!("unexpected prop #3: {other:?}"),
    }
    match &ast.properties[3] {
        CSGProperty::MaxProbQuery { coalition, .. } => {
            assert_eq!(coalition, &Coalition::Resolved(vec![1, 2]));
        }
        other => panic!("unexpected prop #4: {other:?}"),
    }
}

#[test]
fn analyses_multi_module_player_and_non_player_modules() {
    let src = fs::read_to_string("tests/csg/csg_single_player_2_modules.prism").expect("read");
    let mut ast = parse_csg(&src).expect("parse");
    let info = analyse_csg(&mut ast, &HashMap::new()).expect("analyse");

    assert_eq!(info.num_players(), 1);
    assert_eq!(info.player_modules[0], vec!["m1_1", "m1_2"]);
    assert!(info.non_player_modules.is_empty());
    assert_eq!(info.player_actions[0], vec!["a", "b"]);
}

#[test]
fn rejects_unlabelled_command_in_player_module() {
    let src = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [] true -> (s'=1);
        endmodule
    "#;
    let mut ast = parse_csg(src).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject unlabeled player cmd");
    assert!(
        err.to_string().contains("unlabelled"),
        "unexpected error: {err}"
    );
}

#[test]
fn rejects_shared_primary_action_across_players() {
    let src = r#"
        csg
        player p1 m1 endplayer
        player p2 m2 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=1);
        endmodule
        module m2
            t : [0..1] init 0;
            [a] true -> (t'=1);
        endmodule
    "#;
    let mut ast = parse_csg(src).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject overlapping action");
    assert!(
        err.to_string().contains("disjoint"),
        "unexpected error: {err}"
    );
}

#[test]
fn rejects_duplicate_player_actions_in_single_command() {
    let src = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=0);
            [b] true -> (s'=1);
        endmodule
        module obs
            u : [0..1] init 0;
            [a, b] true -> (u'=1);
        endmodule
    "#;
    let mut ast = parse_csg(src).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject same-player pair");
    assert!(
        err.to_string()
            .contains("multiple actions belonging to player"),
        "unexpected error: {err}"
    );
}

#[test]
fn rejects_unknown_action_in_non_player_module() {
    let src = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=1);
        endmodule
        module obs
            u : [0..1] init 0;
            [ghost] true -> (u'=1);
        endmodule
    "#;
    let mut ast = parse_csg(src).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject unowned action");
    assert!(
        err.to_string().contains("not owned by any player"),
        "unexpected error: {err}"
    );
}

#[test]
fn rejects_primed_variable_in_guard_and_cyclic_formula() {
    let primed_guard = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] s'=0 -> (s'=1);
        endmodule
    "#;
    let mut ast = parse_csg(primed_guard).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject primed var in guard");
    assert!(
        err.to_string().contains("primed"),
        "unexpected error: {err}"
    );

    let cyclic_formula = r#"
        csg
        player p1 m1 endplayer
        formula f1 = f2 + 1;
        formula f2 = f1 + 1;
        module m1
            s : [0..1] init 0;
            [a] s = f1 -> (s'=1);
        endmodule
    "#;
    let mut ast = parse_csg(cyclic_formula).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject cyclic formula");
    assert!(
        err.to_string().contains("Cyclic"),
        "unexpected error: {err}"
    );
}

#[test]
fn rejects_module_assigned_to_two_players_and_bad_coalition() {
    let dup_mod = r#"
        csg
        player p1 m1 endplayer
        player p2 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=1);
        endmodule
    "#;
    let mut ast = parse_csg(dup_mod).expect("parse");
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject duplicate owner");
    assert!(
        err.to_string().contains("assigned to multiple players"),
        "unexpected error: {err}"
    );

    let ok_model = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=1);
        endmodule
    "#;
    let mut ast = parse_csg(ok_model).expect("parse");
    let (_, mut props) = parse_csg_props("<<2>> Pmax=? [ F s=1 ]").expect("parse prop");
    ast.properties.append(&mut props);
    let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("must reject out-of-range player");
    assert!(
        err.to_string().contains("out of range"),
        "unexpected error: {err}"
    );
}

#[test]
fn analyses_csg_reward_structures_and_property_resolution() {
    // 1. ids_simple with ids.prop: verifies named reward struct resolution & constant folding (K-1).
    let model_str = fs::read_to_string("tests/csg/ids_simple.prism").expect("read ids");
    let prop_str = fs::read_to_string("tests/csg/ids.prop").expect("read ids prop");
    let mut ast = parse_csg(&model_str).expect("parse ids");
    let (mut p_consts, mut props) = parse_csg_props(&prop_str).expect("parse ids prop");
    ast.constants.append(&mut p_consts);
    ast.properties.append(&mut props);

    let info = analyse_csg(&mut ast, &overrides(&[("rounds", "10"), ("K", "10")]))
        .expect("analyse ids_simple");
    assert_eq!(
        info.reward_struct_names,
        vec![Some("damage".to_string()), Some("i_damage".to_string())]
    );
    assert!(matches!(
        &ast.properties[0],
        CSGProperty::MinRewardQuery {
            reward_struct: RewardStructRef::Resolved(0),
            ..
        }
    ));
    assert!(matches!(
        &ast.properties[1],
        CSGProperty::MinRewardQuery {
            reward_struct: RewardStructRef::Resolved(1),
            ..
        }
    ));
    assert!(matches!(
        &ast.properties[2],
        CSGProperty::MaxRewardQuery {
            reward_struct: RewardStructRef::Resolved(1),
            ..
        }
    ));

    // 2. Default, Name, and 1-based Index resolution + mod(a, b) folding inside rewards.
    let custom_model = r#"
        csg
        player p1 m1 endplayer
        const K = 5;
        formula is_odd = mod(s, 2) = 1;
        module m1
            s : [0..K] init 0;
            [a] s < K -> (s' = s + 1);
            [a] s = K -> true;
        endmodule
        rewards "r_first"
            is_odd : mod(K, 3);
        endrewards
        rewards "r_second"
            [a] true : 1;
        endrewards
    "#;
    let custom_props = r#"
        <<p1>> Rmax=? [ I=mod(7, 4) ]
        <<p1>> R{2}min=? [ C<=2 ]
        <<p1>> R{"r_first"}max=? [ F s=K ]
    "#;
    let mut ast2 = parse_csg(custom_model).expect("parse custom");
    let (_, mut props2) = parse_csg_props(custom_props).expect("parse custom props");
    ast2.properties.append(&mut props2);
    let _info2 = analyse_csg(&mut ast2, &HashMap::new()).expect("analyse custom");
    assert!(matches!(
        &ast2.properties[0],
        CSGProperty::MaxRewardQuery {
            reward_struct: RewardStructRef::Resolved(0),
            ..
        }
    ));
    assert!(matches!(
        &ast2.properties[1],
        CSGProperty::MinRewardQuery {
            reward_struct: RewardStructRef::Resolved(1),
            ..
        }
    ));
    assert!(matches!(
        &ast2.properties[2],
        CSGProperty::MaxRewardQuery {
            reward_struct: RewardStructRef::Resolved(0),
            ..
        }
    ));
}

#[test]
fn rejects_invalid_csg_reward_structures_and_properties() {
    let base = r#"
        csg
        player p1 m1 endplayer
        module m1
            s : [0..1] init 0;
            [a] true -> (s'=1);
            [b] true -> (s'=0);
        endmodule
    "#;

    // Duplicate reward names.
    {
        let src = format!(
            "{base}\nrewards \"r\" true : 1; endrewards\nrewards \"r\" true : 2; endrewards"
        );
        let mut ast = parse_csg(&src).expect("parse");
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("duplicate reward name");
        assert!(
            err.to_string().contains("Duplicate reward structure"),
            "unexpected error: {err}"
        );
    }

    // Unknown action in reward item.
    {
        let src = format!("{base}\nrewards \"r\" [ghost] true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("unknown reward action");
        assert!(err.to_string().contains("not owned by any player"));
    }

    // Two actions from the same player in one reward item.
    {
        let src = format!("{base}\nrewards \"r\" [a, b] true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("same-player reward actions");
        assert!(
            err.to_string()
                .contains("multiple actions belonging to player")
        );
    }

    // Unknown reward structure name in property.
    {
        let src = format!("{base}\nrewards \"r\" true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let (_, mut props) = parse_csg_props(r#"<<p1>> R{"missing"}max=? [ I=1 ]"#).expect("prop");
        ast.properties.append(&mut props);
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("unknown reward struct");
        assert!(err.to_string().contains("Unknown reward structure"));
    }

    // Out-of-range 1-based reward index.
    {
        let src = format!("{base}\nrewards \"r\" true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let (_, mut props) = parse_csg_props("<<p1>> R{2}max=? [ I=1 ]").expect("prop");
        ast.properties.append(&mut props);
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("out-of-range reward index");
        assert!(err.to_string().contains("out of range"));
    }

    // Default reward query on model with no reward structures.
    {
        let mut ast = parse_csg(base).expect("parse");
        let (_, mut props) = parse_csg_props("<<p1>> Rmax=? [ I=1 ]").expect("prop");
        ast.properties.append(&mut props);
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("no reward structures");
        assert!(
            err.to_string().contains("model defines none"),
            "unexpected error: {err}"
        );
    }

    // Negative bound in C<=k and I=k.
    for prop_str in [
        r#"<<p1>> R{"r"}max=? [ C<=-1 ]"#,
        r#"<<p1>> R{"r"}max=? [ I=-1 ]"#,
    ] {
        let src = format!("{base}\nrewards \"r\" true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let (_, mut props) = parse_csg_props(prop_str).expect("prop");
        ast.properties.append(&mut props);
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("negative bound");
        assert!(
            err.to_string().contains("non-negative"),
            "unexpected error: {err}"
        );
    }

    // Non-boolean target in F phi.
    {
        let src = format!("{base}\nrewards \"r\" true : 1; endrewards");
        let mut ast = parse_csg(&src).expect("parse");
        let (_, mut props) = parse_csg_props(r#"<<p1>> R{"r"}max=? [ F s + 1 ]"#).expect("prop");
        ast.properties.append(&mut props);
        let err = analyse_csg(&mut ast, &HashMap::new()).expect_err("non-bool F target");
        assert!(
            err.to_string().contains("must have type bool"),
            "unexpected error: {err}"
        );
    }
}
