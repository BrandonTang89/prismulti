use std::collections::HashMap;
use std::fs;

use prismulti::analyze::analyse_csg;
use prismulti::ast::{CSGProperty, Coalition};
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
