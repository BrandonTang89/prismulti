use std::collections::HashMap;

use prismulti::analyze::{analyse_dtmc, analyse_mdp};
use prismulti::constr_symbolic::build_symbolic_dtmc;
use prismulti::parser::{parse_dtmc, parse_mdp};

#[test]
fn mdp_separates_unlabeled_and_explicit_actions_with_local_nondeterminism() {
    let model = r#"
mdp

module m1
    s1 : [0..2] init 0;

    [] s1=0 -> 0.5 : (s1'=1) + 0.5 : (s1'=2);
    [] s1=0 -> 1.0 : (s1'=2);
    [sync] s1<2 -> (s1'=s1+1);
    [sync] s1=1 -> (s1'=0);
    [only_m1] s1=2 -> (s1'=0);
endmodule

module m2
    s2 : [0..1] init 0;

    [sync] s2=0 -> (s2'=1);
    [] s2=1 -> (s2'=0);
endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analysis failed");

    // Unlabeled commands remain unlabeled in the AST.
    assert!(ast.modules[0].commands[0].labels.is_empty());
    assert!(ast.modules[0].commands[1].labels.is_empty());
    assert!(ast.modules[1].commands[1].labels.is_empty());

    // Deterministic first-appearance order for explicit actions only.
    assert_eq!(info.explicit_actions, vec!["sync", "only_m1"]);
    assert_eq!(info.modules_of_act.len(), 2);
    assert_eq!(info.modules_of_act["sync"], vec!["m1", "m2"]);
    assert_eq!(info.modules_of_act["only_m1"], vec!["m1"]);

    assert!(info.is_sync_action("sync"));
    assert!(!info.is_sync_action("only_m1"));
    assert!(!info.is_sync_action("nonexistent"));

    // Per-module asynchronous command counts and declaration-order listing.
    assert_eq!(info.async_cmd_count("m1"), 2);
    assert_eq!(info.async_cmd_count("m2"), 1);
    assert_eq!(info.async_modules(), vec!["m1", "m2"]);

    // Local nondeterminism counts per (action, module).
    assert_eq!(info.cmd_count_for_action("sync", "m1"), 2);
    assert_eq!(info.cmd_count_for_action("sync", "m2"), 1);
    assert_eq!(info.cmd_count_for_action("only_m1", "m1"), 1);
    assert_eq!(info.cmd_count_for_action("only_m1", "m2"), 0);
}

#[test]
fn mdp_renamed_module_renames_selected_actions_and_preserves_sync_and_unlabeled() {
    let model = r#"
mdp

module p1
    x1 : [0..1] init 0;

    [send1] x1=0 -> (x1'=1);
    [tick] x1=1 -> (x1'=0);
    [] x1=0 -> (x1'=0);
endmodule

module p2 = p1 [ x1=x2, send1=send2 ] endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analysis failed");

    assert_eq!(ast.modules.len(), 2);
    assert_eq!(info.module_names, vec!["p1", "p2"]);

    // p2's [send1] became [send2], [tick] stayed [tick], [] stayed [].
    let p2 = &ast.modules[1];
    assert_eq!(p2.commands[0].labels, vec!["send2"]);
    assert_eq!(p2.commands[1].labels, vec!["tick"]);
    assert!(p2.commands[2].labels.is_empty());

    assert_eq!(info.explicit_actions, vec!["send1", "tick", "send2"]);
    assert_eq!(info.modules_of_act["send1"], vec!["p1"]);
    assert_eq!(info.modules_of_act["send2"], vec!["p2"]);
    assert_eq!(info.modules_of_act["tick"], vec!["p1", "p2"]);
    assert!(info.is_sync_action("tick"));
    assert!(!info.is_sync_action("send1"));
    assert!(!info.is_sync_action("send2"));
    assert_eq!(info.async_cmd_count("p1"), 1);
    assert_eq!(info.async_cmd_count("p2"), 1);
}

#[test]
fn mdp_renamed_module_supports_simultaneous_action_swap() {
    let model = r#"
mdp

module m1
    x1 : [0..1] init 0;

    [a] x1=0 -> (x1'=1);
    [b] x1=1 -> (x1'=0);
endmodule

module m2 = m1 [ x1=x2, a=b, b=a ] endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analysis failed");

    let m2 = &ast.modules[1];
    assert_eq!(m2.commands[0].labels, vec!["b"]);
    assert_eq!(m2.commands[1].labels, vec!["a"]);

    assert_eq!(info.modules_of_act["a"], vec!["m1", "m2"]);
    assert_eq!(info.modules_of_act["b"], vec!["m1", "m2"]);
    assert_eq!(info.cmd_count_for_action("a", "m2"), 1);
    assert_eq!(info.cmd_count_for_action("b", "m2"), 1);
}

#[test]
fn mdp_renamed_module_supports_merging_actions_into_local_nondeterminism() {
    let model = r#"
mdp

module m1
    x1 : [0..1] init 0;

    [a] x1=0 -> (x1'=1);
    [b] x1=0 -> (x1'=0);
endmodule

module m2 = m1 [ x1=x2, a=b ] endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let info = analyse_mdp(&mut ast, &HashMap::new()).expect("analysis failed");

    let m2 = &ast.modules[1];
    assert_eq!(m2.commands[0].labels, vec!["b"]);
    assert_eq!(m2.commands[1].labels, vec!["b"]);

    assert_eq!(info.modules_of_act["a"], vec!["m1"]);
    assert_eq!(info.modules_of_act["b"], vec!["m1", "m2"]);
    assert_eq!(info.cmd_count_for_action("b", "m1"), 1);
    assert_eq!(info.cmd_count_for_action("b", "m2"), 2);
}

#[test]
fn dtmc_action_renaming_and_unlabeled_commands_work_end_to_end() {
    let model = r#"
dtmc

module m1
    x1 : [0..1] init 0;

    [a1] x1=0 -> (x1'=1);
    [] x1=1 -> (x1'=0);
endmodule

module m2 = m1 [ x1=x2, a1=a2 ] endmodule
"#;

    let mut ast = parse_dtmc(model).expect("parse failed");
    let info = analyse_dtmc(&mut ast, &HashMap::new()).expect("analysis failed");

    assert!(ast.modules[0].commands[1].labels.is_empty());
    assert!(ast.modules[1].commands[1].labels.is_empty());
    assert_eq!(info.explicit_actions, vec!["a1", "a2"]);
    assert_eq!(info.modules_of_act["a1"], vec!["m1"]);
    assert_eq!(info.modules_of_act["a2"], vec!["m2"]);
    assert_eq!(info.async_modules(), vec!["m1", "m2"]);

    let mut symbolic = build_symbolic_dtmc(ast, info);
    // All 4 states (x1, x2) in {0,1}x{0,1} are reachable via asynchronous transitions.
    assert_eq!(symbolic.reachable_state_count(), 4);
}

#[test]
fn mdp_rejects_multiple_action_labels_on_single_command() {
    let model = r#"
mdp

module m
    x : [0..1] init 0;
    [a, b] x=0 -> (x'=1);
endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let err = analyse_mdp(&mut ast, &HashMap::new()).expect_err("expected multi-label error");
    assert!(
        err.to_string().contains("Multiple action labels"),
        "unexpected error: {err}"
    );
}

#[test]
fn mdp_rejects_renamed_module_missing_local_var_rename() {
    let model = r#"
mdp

module m1
    x1 : [0..1] init 0;
    [a] x1=0 -> (x1'=1);
endmodule

module m2 = m1 [ a=b ] endmodule
"#;

    let mut ast = parse_mdp(model).expect("parse failed");
    let err =
        analyse_mdp(&mut ast, &HashMap::new()).expect_err("expected missing var rename error");
    assert!(
        err.to_string()
            .contains("doesn't rename the local variable"),
        "unexpected error: {err}"
    );
}
