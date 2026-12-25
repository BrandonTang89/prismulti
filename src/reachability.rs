//! Symbolic forward-BFS reachability analysis for DTMCs, MDPs, and CSGs.
//!
//! Computes the reachable current-state BDD starting from each model's unique
//! initial state and delegates filtering and dead-end completion to
//! [`crate::symbolic_dtmc::SymbolicDTMC::set_reachable_and_filter`],
//! [`crate::symbolic_mdp::SymbolicMDP::set_reachable_and_filter`], or
//! [`crate::symbolic_csg::SymbolicCSG::set_reachable_and_filter`].

use tracing::info;

use crate::dd_manager::{BddNode, dd};
use crate::protected_bdd;
use crate::symbolic_csg::SymbolicCSG;
use crate::symbolic_dtmc::SymbolicDTMC;
use crate::symbolic_mdp::SymbolicMDP;
use crate::symbolic_state_space::SymbolicStateSpace;

/// Forward frontier-BFS reachability over a 0-1 transition relation `R_01(s, s')`.
fn compute_reachable_bfs(
    state: &SymbolicStateSpace,
    init: BddNode,
    trans_rel_01: BddNode,
) -> (BddNode, usize) {
    protected_bdd!(reachable, init);
    protected_bdd!(frontier, init);
    protected_bdd!(image_next);
    protected_bdd!(image_curr);
    protected_bdd!(not_reachable);
    protected_bdd!(new_states);

    let mut iterations = 0usize;

    loop {
        iterations += 1;

        image_next.replace(dd::bdd_and_then_existsabs(
            frontier.get(),
            trans_rel_01,
            state.curr_var_set(),
        ));
        image_curr.replace(dd::bdd_compose_with_map(
            image_next.get(),
            state.curr_to_next_map(),
        ));
        not_reachable.replace(dd::bdd_not(reachable.get()));
        new_states.replace(dd::bdd_and(image_curr.get(), not_reachable.get()));

        if new_states.get() == dd::bdd_zero() {
            break;
        }
        reachable.set(dd::bdd_or(reachable.get(), new_states.get()));
        frontier.replace(new_states.get());
    }

    (reachable.get(), iterations)
}

/// Computes reachable states from the initial state and filters DTMC transitions.
pub fn compute_reachable_and_filter(dtmc: &mut SymbolicDTMC) {
    let init = dtmc.get_init_bdd();
    protected_bdd!(trans_rel, dd::add_to_bdd(dtmc.transitions()));

    let (reachable, iterations) = compute_reachable_bfs(&dtmc.state, init, trans_rel.get());
    protected_bdd!(reachable_root, reachable);
    dtmc.set_reachable_and_filter(reachable_root.get());

    let reachable_states = dtmc.reachable_state_count();
    info!(
        "Reachability (BFS): {} iterations, reachable states: {}",
        iterations, reachable_states
    );
}

/// Computes reachable states from the initial state and filters MDP transitions.
pub fn compute_reachable_and_filter_mdp(mdp: &mut SymbolicMDP) {
    let init = mdp.get_init_bdd();
    protected_bdd!(trans_01, dd::add_to_bdd(mdp.transitions()));
    protected_bdd!(
        trans_rel,
        dd::bdd_exists_abstract(trans_01.get(), mdp.nd_var_set())
    );

    let (reachable, iterations) = compute_reachable_bfs(&mdp.state, init, trans_rel.get());
    protected_bdd!(reachable_root, reachable);
    mdp.set_reachable_and_filter(reachable_root.get());

    let reachable_states = mdp.reachable_state_count();
    let valid_choices = mdp.valid_choice_count();
    info!(
        "MDP Reachability (BFS): {} iterations, reachable states: {}, valid choices: {}",
        iterations, reachable_states, valid_choices
    );
}

/// Computes reachable states from the initial state and filters CSG transitions.
pub fn compute_reachable_and_filter_csg(csg: &mut SymbolicCSG) {
    let init = csg.get_init_bdd();
    protected_bdd!(trans_01, dd::add_to_bdd(csg.transitions()));
    protected_bdd!(
        trans_det,
        dd::bdd_exists_abstract(trans_01.get(), csg.all_act_var_set())
    );

    let (reachable, iterations) = compute_reachable_bfs(&csg.state, init, trans_det.get());
    protected_bdd!(reachable_root, reachable);
    csg.set_reachable_and_filter(reachable_root.get());

    let reachable_states = csg.reachable_state_count();
    let avail_choices = csg.available_choice_count();
    info!(
        "CSG Reachability (BFS): {} iterations, reachable states: {}, available (state, action) tuples: {}",
        iterations, reachable_states, avail_choices
    );
}
