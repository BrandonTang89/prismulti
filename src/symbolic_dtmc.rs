//! Symbolic Discrete-Time Markov Chain (DTMC) decision-diagram container.
//!
//! Wraps the 2D transition ADD `P(s, s')` and its 0-1 support BDD `P_01(s, s')`,
//! embedding [`crate::symbolic_state_space::SymbolicStateSpace`] via `Deref`/`DerefMut`.

use std::cell::OnceCell;
use std::ops::{Deref, DerefMut};

use tracing::info;

use crate::analyze::DTMCModelInfo;
use crate::ast::DTMCAst;
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::{ProtectedAddSlot, ProtectedBddSlot};
use crate::dd_manager::{AddNode, BddNode};
use crate::symbolic_state_space::SymbolicStateSpace;
use crate::{protected_add, protected_bdd};

/// Symbolic DTMC representation used by construction and analysis passes.
pub struct SymbolicDTMC {
    /// Owned model AST.
    pub ast: DTMCAst,

    /// Owned model analysis information.
    pub info: DTMCModelInfo,

    /// ADD transition relation P(s,s').
    transitions: ProtectedAddSlot,

    // == Values derived after construction ==
    /// 0-1 BDD support of filtered transitions.
    transitions_01: OnceCell<ProtectedBddSlot>,

    /// Shared DD manager, state-variable encoding, and cached state-space BDDs.
    ///
    /// IMPORTANT: Must remain the LAST field so `transitions` and `transitions_01`
    /// unprotect before `state.mgr` releases `sylvan_api_mutex`.
    pub(crate) state: SymbolicStateSpace,
}

impl Deref for SymbolicDTMC {
    type Target = SymbolicStateSpace;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl DerefMut for SymbolicDTMC {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

impl SymbolicDTMC {
    /// Create an empty symbolic DTMC and allocate base roots.
    pub fn new(ast: DTMCAst, info: DTMCModelInfo) -> Self {
        // Construct `state` first so `DDManager` acquires `sylvan_api_mutex`
        // before creating any `Protected*Slot` roots.
        let state = SymbolicStateSpace::new();
        Self {
            ast,
            info,
            transitions: ProtectedAddSlot::default(),
            transitions_01: OnceCell::new(),
            state,
        }
    }

    /// Returns the transition ADD `P(s, s')`.
    #[inline]
    pub fn transitions(&self) -> AddNode {
        self.transitions.get()
    }

    /// Replaces the protected transition ADD `P(s, s')`.
    #[inline]
    pub(crate) fn set_transitions(&mut self, transitions: AddNode) {
        self.transitions.set(transitions);
    }

    /// Returns a shared reference to the underlying symbolic state space.
    #[inline]
    pub fn state(&self) -> &SymbolicStateSpace {
        &self.state
    }

    /// Total number of variables used.
    pub fn total_variable_count(&self) -> u32 {
        let (curr, next) = self.state.state_variable_counts();
        curr + next
    }

    /// Human-readable summary of transition relation statistics.
    pub fn describe(&mut self) -> Vec<String> {
        let mut desc = Vec::new();
        desc.push("Variables:\n".into());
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

        let (curr_bits, next_bits) = self.state.state_variable_counts();
        let stats = dd::add_stats(self.transitions.get(), curr_bits + next_bits);
        desc.push(format!(
            "Num Nodes ADD: {}, Num Terminals: {}, Transitions(minterms): {}\n",
            stats.node_count, stats.terminal_count, stats.minterms
        ));
        desc
    }

    /// Returns the cached initial-state BDD, building it on first access.
    pub fn get_init_bdd(&mut self) -> BddNode {
        self.state.get_init_bdd(&self.ast.modules, &self.info)
    }

    /// Takes ownership of the reachable states BDD, filters unreachable transitions,
    /// adds self-loops to dead-end states, and sets `transitions_01`.
    pub fn set_reachable_and_filter(&mut self, reachable: BddNode) {
        assert!(
            self.transitions_01.get().is_none(),
            "Transitions 0-1 should be set based on reachable states"
        );
        self.state.set_reachable_bdd(reachable);

        // Filter the transition relation
        protected_add!(reachable_add, dd::bdd_to_add(reachable));
        let old_transitions = self.transitions.get();
        self.transitions
            .set(dd::add_times(old_transitions, reachable_add.get()));

        // Filter the 0-1 transition relation
        protected_bdd!(filtered_01, dd::add_to_bdd(self.transitions.get()));

        // Add self-loops to dead-end states
        protected_bdd!(
            out_curr,
            dd::bdd_exists_abstract(filtered_01.get(), self.state.next_var_set())
        );

        protected_bdd!(not_out_curr, dd::bdd_not(out_curr.get()));

        protected_bdd!(dead_end_curr, dd::bdd_and(reachable, not_out_curr.get()));

        let dead_end_count = dd::bdd_count_minterms(
            dead_end_curr.get(),
            self.state.curr_var_indices.len() as u32,
        );

        if dead_end_count > 0 {
            let curr_next_eq = self.state.get_curr_next_identity_bdd();
            protected_bdd!(self_loops, dd::bdd_and(dead_end_curr.get(), curr_next_eq));

            // Set transitions_01 to include self-loops on dead-end states
            self.transitions_01
                .set(ProtectedBddSlot::new(dd::bdd_or(
                    filtered_01.get(),
                    self_loops.get(),
                )))
                .expect("Transitions 0-1 should only be set once");

            // Set transitions to include self-loops on dead-end states
            protected_add!(self_loops_add, dd::bdd_to_add(self_loops.get()));
            let original_trans = self.transitions.get();
            self.transitions
                .set(dd::add_plus(original_trans, self_loops_add.get()));
        } else {
            self.transitions_01
                .set(ProtectedBddSlot::new(filtered_01.get()))
                .expect("Transitions 0-1 should only be set once");
        }

        info!("Added self-loops to {} dead-end states", dead_end_count);
    }

    /// Returns the cached filtered 0-1 transition relation.
    pub fn get_transitions_01(&self) -> BddNode {
        self.transitions_01
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Transitions 0-1 should be set based on reachable states")
    }
}
