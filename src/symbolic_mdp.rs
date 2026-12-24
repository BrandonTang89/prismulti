//! Symbolic Markov Decision Process (MDP) decision-diagram container.
//!
//! Stores the 3D transition ADD `T(s, a, s')`, its 0-1 support BDD `T_01(s, a, s')`,
//! valid `(state, choice)` BDD `M(s, a) = Exists s'. T_01(s, a, s')`, and top-level
//! nondeterministic choice variables `(A_sel, A_local)`, embedding
//! [`crate::symbolic_state_space::SymbolicStateSpace`] via `Deref`/`DerefMut`.

use std::cell::OnceCell;
use std::ops::{Deref, DerefMut};

use tracing::info;

use crate::analyze::MDPModelInfo;
use crate::ast::MDPAst;
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::{ProtectedAddSlot, ProtectedBddSlot, ProtectedVarSetSlot};
use crate::dd_manager::{AddNode, BDDVAR, BddNode, VarSet};
use crate::symbolic_state_space::SymbolicStateSpace;
use crate::{protected_add, protected_bdd};

/// Symbolic MDP representation storing the 3D transition relation `T(s, a, s')`,
/// its 0-1 support `T_01(s, a, s')`, and valid `(state, choice)` pairs `M(s, a)`.
pub struct SymbolicMDP {
    /// Owned model AST.
    pub ast: MDPAst,

    /// Owned model analysis information.
    pub info: MDPModelInfo,

    /// Selector DD variable indices (at the very top of the DD).
    pub nd_sel_var_indices: Vec<BDDVAR>,
    /// Shared local-choice DD variable indices (immediately below selector vars).
    pub nd_local_var_indices: Vec<BDDVAR>,
    /// All nondeterministic choice DD variable indices (`nd_sel ++ nd_local`).
    pub nd_var_indices: Vec<BDDVAR>,
    /// Sylvan variable set over all nondeterministic choice variables.
    nd_var_set: ProtectedVarSetSlot,

    /// 3D transition ADD `T(s, a, s')` in `[0, 1]`.
    transitions: ProtectedAddSlot,

    // == Values derived after reachability & deadlock completion ==
    /// 0-1 BDD support `T_01(s, a, s') = (T(s, a, s') > 0)`.
    transitions_01: OnceCell<ProtectedBddSlot>,

    /// Valid `(state, choice)` BDD `M(s, a) = Exists s'. T_01(s, a, s')`.
    valid_choices: OnceCell<ProtectedBddSlot>,

    /// Shared DD manager, state-variable encoding, and cached state-space BDDs.
    ///
    /// IMPORTANT: Must remain the LAST field so all `Protected*Slot` roots on
    /// `SymbolicMDP` unprotect before `state.mgr` releases `sylvan_api_mutex`.
    pub(crate) state: SymbolicStateSpace,
}

impl Deref for SymbolicMDP {
    type Target = SymbolicStateSpace;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl DerefMut for SymbolicMDP {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

impl SymbolicMDP {
    /// Create an empty symbolic MDP and allocate base roots.
    pub fn new(ast: MDPAst, info: MDPModelInfo) -> Self {
        // Construct `state` first so `DDManager` acquires `sylvan_api_mutex`
        // before creating any `Protected*Slot` roots.
        let state = SymbolicStateSpace::new();
        Self {
            ast,
            info,
            nd_sel_var_indices: Vec::new(),
            nd_local_var_indices: Vec::new(),
            nd_var_indices: Vec::new(),
            nd_var_set: ProtectedVarSetSlot::default(),
            transitions: ProtectedAddSlot::default(),
            transitions_01: OnceCell::new(),
            valid_choices: OnceCell::new(),
            state,
        }
    }

    /// Returns the 3D transition ADD `T(s, a, s')`.
    #[inline]
    pub fn transitions(&self) -> AddNode {
        self.transitions.get()
    }

    /// Replaces the protected 3D transition ADD `T(s, a, s')`.
    #[inline]
    pub(crate) fn set_transitions(&mut self, transitions: AddNode) {
        self.transitions.set(transitions);
    }

    /// Returns the Sylvan variable set over all nondeterministic choice variables.
    #[inline]
    pub fn nd_var_set(&self) -> VarSet {
        self.nd_var_set.get()
    }

    /// Replaces the protected nondeterministic choice variable set.
    #[inline]
    pub(crate) fn set_nd_var_set(&mut self, nd_var_set: VarSet) {
        self.nd_var_set.set(nd_var_set);
    }

    /// Returns a shared reference to the underlying symbolic state space.
    #[inline]
    pub fn state(&self) -> &SymbolicStateSpace {
        &self.state
    }

    /// Number of nondeterministic choice variables (`A_sel + A_local`).
    pub fn nd_variable_count(&self) -> u32 {
        self.nd_var_indices.len() as u32
    }

    /// Total number of variables used (`nd + curr + next`).
    pub fn total_variable_count(&self) -> u32 {
        let (curr, next) = self.state.state_variable_counts();
        self.nd_variable_count() + curr + next
    }

    /// Number of valid `(state, choice)` pairs across all reachable states.
    pub fn valid_choice_count(&self) -> u64 {
        dd::bdd_count_minterms(
            self.get_valid_choices(),
            self.state.curr_var_indices.len() as u32 + self.nd_variable_count(),
        )
    }

    /// Returns the cached initial-state BDD, building it on first access.
    pub fn get_init_bdd(&mut self) -> BddNode {
        self.state.get_init_bdd(&self.ast.modules, &self.info)
    }

    /// Human-readable summary of MDP transition relation statistics.
    pub fn describe(&mut self) -> Vec<String> {
        let mut desc = Vec::new();
        desc.push(format!(
            "Nondeterministic variables: sel {:?}, local {:?}\n",
            self.nd_sel_var_indices, self.nd_local_var_indices
        ));
        desc.push("State variables:\n".into());
        for (var_name, curr_nodes) in &self.state.curr_name_to_indices {
            let next_nodes = &self.state.next_name_to_indices[var_name];
            desc.push(format!(
                "  {}: curr nodes {:?}, next nodes {:?}\n",
                var_name, curr_nodes, next_nodes
            ));
        }

        desc.push(format!(
            "Transitions ADD node ID: {:?}\n",
            self.transitions.get()
        ));
        desc.push(format!(
            "Transitions 0-1 BDD node ID: {:?}\n",
            self.transitions_01.get().map(ProtectedBddSlot::get)
        ));
        desc.push(format!(
            "Valid choices BDD node ID: {:?}\n",
            self.valid_choices.get().map(ProtectedBddSlot::get)
        ));

        let stats = dd::add_stats(self.transitions.get(), self.total_variable_count());
        desc.push(format!(
            "Reachable states: {}, Choices: {}, Num Nodes ADD: {}, Num Terminals: {}, Transitions(minterms): {}\n",
            self.state.reachable_state_count(),
            self.valid_choice_count(),
            stats.node_count,
            stats.terminal_count,
            stats.minterms
        ));
        desc
    }

    /// Stores the reachable-state BDD, filters unreachable transitions, computes
    /// `transitions_01` and `valid_choices`, and adds canonical `nd_zero` self-loops
    /// to any reachable dead-end states.
    pub fn set_reachable_and_filter(&mut self, reachable: BddNode) {
        assert!(
            self.transitions_01.get().is_none(),
            "Transitions 0-1 should be set based on reachable states"
        );
        assert!(
            self.valid_choices.get().is_none(),
            "Valid choices should be set based on reachable states"
        );
        self.state.set_reachable_bdd(reachable);

        // Filter transitions to reachable current states.
        protected_add!(reachable_add, dd::bdd_to_add(reachable));
        let old_transitions = self.transitions.get();
        self.transitions
            .set(dd::add_times(old_transitions, reachable_add.get()));

        // Filtered 0-1 transition relation T_01(s, a, s').
        protected_bdd!(filtered_01, dd::add_to_bdd(self.transitions.get()));

        // Enabled (state, choice) pairs: M(s, a) = Exists s'. T_01(s, a, s').
        protected_bdd!(
            filtered_valid_choices,
            dd::bdd_exists_abstract(filtered_01.get(), self.state.next_var_set())
        );

        // States with at least one enabled choice: out(s) = Exists a. M(s, a).
        protected_bdd!(
            out_curr,
            dd::bdd_exists_abstract(filtered_valid_choices.get(), self.nd_var_set.get())
        );
        protected_bdd!(not_out_curr, dd::bdd_not(out_curr.get()));
        protected_bdd!(dead_end_curr, dd::bdd_and(reachable, not_out_curr.get()));

        let dead_end_count = dd::bdd_count_minterms(
            dead_end_curr.get(),
            self.state.curr_var_indices.len() as u32,
        );

        if dead_end_count > 0 {
            protected_bdd!(
                nd_zero,
                dd::encode_zero_bdd(&self.state.mgr, &self.nd_var_indices)
            );
            protected_bdd!(
                dead_end_choices,
                dd::bdd_and(dead_end_curr.get(), nd_zero.get())
            );
            let curr_next_eq = self.state.get_curr_next_identity_bdd();
            protected_bdd!(
                self_loops,
                dd::bdd_and(dead_end_choices.get(), curr_next_eq)
            );

            self.transitions_01
                .set(ProtectedBddSlot::new(dd::bdd_or(
                    filtered_01.get(),
                    self_loops.get(),
                )))
                .expect("Transitions 0-1 should only be set once");

            self.valid_choices
                .set(ProtectedBddSlot::new(dd::bdd_or(
                    filtered_valid_choices.get(),
                    dead_end_choices.get(),
                )))
                .expect("Valid choices should only be set once");

            protected_add!(self_loops_add, dd::bdd_to_add(self_loops.get()));
            let original_trans = self.transitions.get();
            self.transitions
                .set(dd::add_plus(original_trans, self_loops_add.get()));
        } else {
            self.transitions_01
                .set(ProtectedBddSlot::new(filtered_01.get()))
                .expect("Transitions 0-1 should only be set once");
            self.valid_choices
                .set(ProtectedBddSlot::new(filtered_valid_choices.get()))
                .expect("Valid choices should only be set once");
        }

        info!("Added self-loops to {} dead-end states", dead_end_count);
    }

    /// Returns the cached filtered 0-1 transition relation `T_01(s, a, s')`.
    pub fn get_transitions_01(&self) -> BddNode {
        self.transitions_01
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Transitions 0-1 should be set based on reachable states")
    }

    /// Returns the cached valid `(state, choice)` BDD `M(s, a)`.
    pub fn get_valid_choices(&self) -> BddNode {
        self.valid_choices
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Valid choices should be set based on reachable states")
    }
}
