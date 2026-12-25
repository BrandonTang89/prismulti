use std::fs;
use std::path::Path;

use prismulti::ast::{CSGProperty, Coalition, PlayerRef, RewardFormula, RewardStructRef};
use prismulti::parser::{parse_csg, parse_csg_props};

#[test]
fn parses_all_csg_fixture_models() {
    let dir = Path::new("tests/csg");
    let mut prism_files: Vec<_> = fs::read_dir(dir)
        .expect("read tests/csg directory")
        .filter_map(|entry| {
            let path = entry.expect("dir entry").path();
            (path.extension().and_then(|s| s.to_str()) == Some("prism")).then_some(path)
        })
        .collect();
    prism_files.sort();
    assert!(
        prism_files.len() >= 20,
        "expected at least 20 CSG .prism fixtures, found {}",
        prism_files.len()
    );

    for path in prism_files {
        let src = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let ast = parse_csg(&src)
            .unwrap_or_else(|e| panic!("failed to parse CSG {}: {e}", path.display()));
        assert!(
            !ast.model.players.is_empty(),
            "expected players in {}",
            path.display()
        );
        assert!(
            !ast.modules.is_empty(),
            "expected modules in {}",
            path.display()
        );
    }
}

#[test]
fn parses_all_csg_fixture_prop_files_and_preserves_indices() {
    let cases = [
        ("tests/csg/csg_single_player_next.prop", 1, 1, 0, 0),
        ("tests/csg/csg_two_player_indep.prop", 3, 3, 0, 0),
        ("tests/csg/csg_two_player_indep_random.prop", 2, 2, 0, 0),
        ("tests/csg/csg_two_player_dep.prop", 2, 2, 0, 0),
        ("tests/csg/csg_three_player.prop", 4, 4, 0, 0),
        ("tests/csg/csg_precomp0_test.prop", 1, 1, 0, 0),
        ("tests/csg/csg_precomp1_test.prop", 1, 1, 0, 0),
        ("tests/csg/jamming.prop", 2, 1, 1, 0),
        ("tests/csg/rps2.prop", 8, 5, 3, 0),
        ("tests/csg/rps2_rounds.prop", 4, 2, 2, 0),
        ("tests/csg/aloha_backoff2.prop", 5, 1, 1, 3),
        ("tests/csg/aloha_backoff3.prop", 9, 2, 2, 5),
        ("tests/csg/robot_coordination2.prop", 7, 2, 1, 4),
        ("tests/csg/ids.prop", 5, 0, 5, 0),
    ];

    for (path, total, expected_prob, expected_rew, expected_nz) in cases {
        let src = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let (_consts, props) =
            parse_csg_props(&src).unwrap_or_else(|e| panic!("parse {path}: {e}"));
        assert_eq!(
            props.len(),
            total,
            "total property count mismatch in {path}"
        );

        let prob_count = props
            .iter()
            .filter(|p| {
                matches!(
                    p,
                    CSGProperty::MaxProbQuery { .. } | CSGProperty::MinProbQuery { .. }
                )
            })
            .count();
        let rew_count = props
            .iter()
            .filter(|p| {
                matches!(
                    p,
                    CSGProperty::MaxRewardQuery { .. } | CSGProperty::MinRewardQuery { .. }
                )
            })
            .count();
        let nz_count = props
            .iter()
            .filter(|p| matches!(p, CSGProperty::NonZeroSumQuery(_)))
            .count();

        assert_eq!(prob_count, expected_prob, "prob count mismatch in {path}");
        assert_eq!(rew_count, expected_rew, "reward count mismatch in {path}");
        assert_eq!(
            nz_count, expected_nz,
            "nonzero-sum count mismatch in {path}"
        );
    }
}

#[test]
fn parses_coalition_forms_formulas_builtins_and_primed_rhs() {
    let model = r#"
        csg
        player p1 m1 endplayer
        player p2 m2 endplayer

        const N = 4;
        formula cap = min(N, max(1, floor(pow(2, 2) / 2)));

        module m1
            s : [0..N] init 0;
            [a1, b1] s < cap -> (s' = min(N, (t' = 1) ? s + 1 : s));
        endmodule

        module m2
            t : [0..1] init 0;
            [b1] true -> 0.5 : (t' = 0) + 0.5 : (t' = 1);
        endmodule
    "#;
    let ast = parse_csg(model).expect("parse CSG with formulas, builtins, and primed RHS");
    assert_eq!(ast.formulas.len(), 1);
    assert_eq!(ast.formulas[0].name, "cap");
    assert_eq!(ast.constants.len(), 1);
    assert_eq!(ast.constants[0].0, "N");

    let prop_src = r#"
        <<*>> Pmax=? [ F s=4 ]
        <<>> Pmin=? [ G<=3 s<4 ]
        <<1, 2>> Pmax=? [ s<4 U<=2 s=4 ]
        <<p1>> Pmin=? [ s=0 R s<4 ]
    "#;
    let (_consts, props) = parse_csg_props(prop_src).expect("parse CSG coalition forms");
    assert_eq!(props.len(), 4);

    match &props[0] {
        CSGProperty::MaxProbQuery { coalition, .. } => assert_eq!(coalition, &Coalition::All),
        other => panic!("unexpected prop[0]: {other:?}"),
    }
    match &props[1] {
        CSGProperty::MinProbQuery { coalition, .. } => {
            assert_eq!(coalition, &Coalition::Players(vec![]))
        }
        other => panic!("unexpected prop[1]: {other:?}"),
    }
    match &props[2] {
        CSGProperty::MaxProbQuery { coalition, .. } => {
            assert_eq!(
                coalition,
                &Coalition::Players(vec![PlayerRef::Index(1), PlayerRef::Index(2)])
            )
        }
        other => panic!("unexpected prop[2]: {other:?}"),
    }
    match &props[3] {
        CSGProperty::MinProbQuery { coalition, .. } => {
            assert_eq!(
                coalition,
                &Coalition::Players(vec![PlayerRef::Name("p1".to_string())])
            )
        }
        other => panic!("unexpected prop[3]: {other:?}"),
    }
}

#[test]
fn parses_csg_reward_blocks_and_structured_reward_queries() {
    let reward_models: &[(&str, &[Option<&str>])] = &[
        (
            "tests/csg/csg_rock_paper_scissors.prism",
            &[Some("utility1"), Some("utility2")],
        ),
        (
            "tests/csg/rps2.prism",
            &[Some("utility1"), Some("utility2")],
        ),
        ("tests/csg/jamming4.prism", &[Some("rew")]),
        ("tests/csg/aloha_backoff3.prism", &[Some("time")]),
        (
            "tests/csg/robot_coordination2.prism",
            &[Some("time1"), Some("time2")],
        ),
        (
            "tests/csg/ids_simple.prism",
            &[Some("damage"), Some("i_damage")],
        ),
        ("tests/csg/power_control2.prism", &[Some("r1"), Some("r2")]),
        (
            "tests/csg/public_good_game2.prism",
            &[Some("r1i"), Some("r2i"), Some("done1"), Some("done2")],
        ),
    ];

    for &(path, expected_names) in reward_models {
        let src = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let ast = parse_csg(&src).unwrap_or_else(|e| panic!("parse {path}: {e}"));
        let actual_names: Vec<Option<&str>> =
            ast.rewards.iter().map(|r| r.name.as_deref()).collect();
        assert_eq!(
            actual_names, expected_names,
            "reward structure names mismatch in {path}"
        );
        for rew in &ast.rewards {
            assert!(!rew.items.is_empty(), "empty reward struct in {path}");
        }
    }

    // Verify csg_rock_paper_scissors has both state (actions=None) and transition rewards.
    let rps_src = fs::read_to_string("tests/csg/csg_rock_paper_scissors.prism").expect("read");
    let rps_ast = parse_csg(&rps_src).expect("parse");
    assert!(rps_ast.rewards[0].items.iter().any(|i| i.actions.is_none()));
    assert!(rps_ast.rewards[0].items.iter().any(|i| i.actions.is_some()));

    // Verify all CSG reward query syntaxes (named, 1-based index, default, I=k, C<=k, F phi, C).
    let prop_src = r#"
        <<p1>> R{"utility1"}max=? [ I=3 ]
        <<p1>> R{2}min=? [ C<=5 ]
        <<p1, p2>> Rmax=? [ F win=1 ]
        <<p1>> Rmin=? [ C ]
    "#;
    let (_consts, props) = parse_csg_props(prop_src).expect("parse CSG reward query forms");
    assert_eq!(props.len(), 4);
    assert!(matches!(
        &props[0],
        CSGProperty::MaxRewardQuery {
            reward_struct: RewardStructRef::Name(n),
            formula: RewardFormula::Instantaneous(_),
            ..
        } if n == "utility1"
    ));
    assert!(matches!(
        &props[1],
        CSGProperty::MinRewardQuery {
            reward_struct: RewardStructRef::Index(2),
            formula: RewardFormula::BoundedCumulative(_),
            ..
        }
    ));
    assert!(matches!(
        &props[2],
        CSGProperty::MaxRewardQuery {
            reward_struct: RewardStructRef::Default,
            formula: RewardFormula::Reachability(_),
            ..
        }
    ));
    assert!(matches!(
        &props[3],
        CSGProperty::MinRewardQuery {
            reward_struct: RewardStructRef::Default,
            formula: RewardFormula::TotalCumulative,
            ..
        }
    ));
}
