//! Shared symbolic state-space encoding and Sylvan DD manager wrapper.
//!
//! Embedded by both [`crate::symbolic_dtmc::SymbolicDTMC`] and
//! [`crate::symbolic_mdp::SymbolicMDP`] to manage interleaved current/next state
//! variables, swap maps, and lazily cached state-space BDDs (`init`, `reachable`,
//! and `(curr == next)` identity).

use std::cell::OnceCell;
use std::collections::HashMap;

use tracing::trace;

use crate::analyze::BasicModelInfo;
use crate::ast::utils::init_value;
use crate::ast::{Expr, Module, VarType};
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::{ProtectedBddSlot, ProtectedMapSlot, ProtectedVarSetSlot};
use crate::dd_manager::{BDDVAR, BddMap, BddNode, DDManager, VarSet};
use crate::protected_bdd;

/// Shared DD manager, interleaved current/next state encoding, and cached state-space BDDs.
///
/// Embedded by both [`crate::symbolic_dtmc::SymbolicDTMC`] and
/// [`crate::symbolic_mdp::SymbolicMDP`].
pub struct SymbolicStateSpace {
    /// Variable name -> current-state DD bit indices (LSB..MSB).
    pub curr_name_to_indices: HashMap<String, Vec<BDDVAR>>,
    /// Variable name -> next-state DD bit indices (LSB..MSB).
    pub next_name_to_indices: HashMap<String, Vec<BDDVAR>>,
    /// DD variable index -> human-friendly name used in DOT output.
    pub dd_var_names: HashMap<BDDVAR, String>,

    /// Current-state variable indices aligned with `next_var_indices`.
    pub curr_var_indices: Vec<BDDVAR>,
    /// Next-state variable indices aligned with `curr_var_indices`.
    pub next_var_indices: Vec<BDDVAR>,
    /// Map to swap current-state variables with next-state variables in a DD.
    curr_to_next_map: ProtectedMapSlot,

    /// Variable set over all next-state variables.
    next_var_set: ProtectedVarSetSlot,
    /// Variable set over all current-state variables.
    curr_var_set: ProtectedVarSetSlot,

    /// Initial state over current-state variables as a 0-1 BDD.
    init: OnceCell<ProtectedBddSlot>,

    /// Cached BDD for `(curr == next)` over all state bits.
    curr_next_identity: OnceCell<ProtectedBddSlot>,

    /// Reachable states over current-state variables as a 0-1 BDD.
    reachable: OnceCell<ProtectedBddSlot>,

    /// Decision diagram manager holding `sylvan_api_mutex`.
    ///
    /// IMPORTANT: Must remain the LAST field so all `Protected*Slot` roots
    /// call `Sylvan_mtbdd_unprotect` before `DDManager` releases the mutex.
    pub(crate) mgr: DDManager,
}

impl SymbolicStateSpace {
    /// Create an empty symbolic state space with a fresh DD manager.
    pub fn new() -> Self {
        // Initialize DDManager first so Sylvan runtime & API mutex are acquired
        // before creating any default `Protected*Slot` roots.
        let mgr = DDManager::new();
        Self {
            curr_name_to_indices: HashMap::new(),
            next_name_to_indices: HashMap::new(),
            dd_var_names: HashMap::new(),
            curr_var_indices: Vec::new(),
            next_var_indices: Vec::new(),
            curr_to_next_map: ProtectedMapSlot::default(),
            next_var_set: ProtectedVarSetSlot::default(),
            curr_var_set: ProtectedVarSetSlot::default(),
            init: OnceCell::new(),
            curr_next_identity: OnceCell::new(),
            reachable: OnceCell::new(),
            mgr,
        }
    }

    /// Returns the protected variable-swap map between current and next state variables.
    #[inline]
    pub fn curr_to_next_map(&self) -> BddMap {
        self.curr_to_next_map.get()
    }

    /// Returns the protected Sylvan variable set over all next-state variables.
    #[inline]
    pub fn next_var_set(&self) -> VarSet {
        self.next_var_set.get()
    }

    /// Returns the protected Sylvan variable set over all current-state variables.
    #[inline]
    pub fn curr_var_set(&self) -> VarSet {
        self.curr_var_set.get()
    }

    /// Returns a shared reference to the owned DD manager.
    #[inline]
    pub fn mgr(&self) -> &DDManager {
        &self.mgr
    }

    /// Allocates interleaved `(curr, next)` DD variables for every module local variable
    /// and builds `curr_var_set`, `next_var_set`, and `curr_to_next_map`.
    ///
    /// Any DD variables allocated beforehand (such as MDP nondeterministic choice variables)
    /// remain above state variables in the Sylvan ordering.
    pub fn allocate_state_vars(&mut self, modules: &[Module]) {
        for module in modules {
            for var_decl in &module.local_vars {
                let var_name = &var_decl.name;
                let num_bits = match &var_decl.var_type {
                    VarType::Bool => 1,
                    VarType::BoundedInt { lo, hi } => {
                        let lo_val = match lo.as_ref() {
                            Expr::IntLit(val) => *val,
                            _ => panic!("Expected integer literal for variable bounds"),
                        };
                        let hi_val = match hi.as_ref() {
                            Expr::IntLit(val) => *val,
                            _ => panic!("Expected integer literal for variable bounds"),
                        };
                        let range_size = hi_val - lo_val + 1;
                        match range_size {
                            0 => panic!("Invalid variable bounds: lo must be <= hi"),
                            1 => panic!("Variable '{}' has only one possible value", var_name),
                            _ => (range_size - 1).ilog2() + 1,
                        }
                    }
                };

                let mut curr_indices = Vec::with_capacity(num_bits as usize);
                let mut next_indices = Vec::with_capacity(num_bits as usize);
                for _ in 0..num_bits {
                    let curr = self.mgr.new_var();
                    let next = self.mgr.new_var();

                    curr_indices.push(curr);
                    next_indices.push(next);
                }

                for (i, &curr) in curr_indices.iter().enumerate() {
                    self.dd_var_names
                        .insert(curr, format!("{}_{}", var_name, i));
                }
                for (i, &next) in next_indices.iter().enumerate() {
                    self.dd_var_names
                        .insert(next, format!("{}'_{}", var_name, i));
                }

                self.curr_name_to_indices
                    .insert(var_name.clone(), curr_indices);
                self.next_name_to_indices
                    .insert(var_name.clone(), next_indices);

                trace!(
                    "Allocated var '{}' with curr BDD vars: {:?}",
                    var_name, self.curr_name_to_indices[var_name]
                );
                trace!(
                    "Allocated var '{}' with next BDD vars: {:?}",
                    var_name, self.next_name_to_indices[var_name]
                );
            }
        }

        let mut curr_var_indices = Vec::new();
        let mut next_var_indices = Vec::new();
        for module in modules {
            for var_decl in &module.local_vars {
                let var_name = &var_decl.name;
                for (&curr, &next) in self.curr_name_to_indices[var_name]
                    .iter()
                    .zip(self.next_name_to_indices[var_name].iter())
                {
                    curr_var_indices.push(curr);
                    next_var_indices.push(next);
                }
            }
        }

        let curr_var_set = dd::var_set_from_indices(&curr_var_indices);
        self.curr_var_set.set(curr_var_set);
        let next_var_set = dd::var_set_from_indices(&next_var_indices);
        self.next_var_set.set(next_var_set);

        self.curr_to_next_map.set(dd::build_swap_map(
            &self.mgr,
            &curr_var_indices,
            &next_var_indices,
        ));

        self.curr_var_indices = curr_var_indices;
        self.next_var_indices = next_var_indices;
    }

    /// Number of state variables in the current/next encoding.
    pub fn state_variable_counts(&self) -> (u32, u32) {
        let curr = self
            .curr_name_to_indices
            .values()
            .map(|v| v.len() as u32)
            .sum();
        let next = self
            .next_name_to_indices
            .values()
            .map(|v| v.len() as u32)
            .sum();
        (curr, next)
    }

    /// Number of reachable states.
    pub fn reachable_state_count(&self) -> u64 {
        dd::bdd_count_minterms(
            self.reachable
                .get()
                .map(ProtectedBddSlot::get)
                .expect("Reachable states should be computed by now"),
            self.curr_var_indices.len() as u32,
        )
    }

    fn build_identity_transition_bdd(&self) -> BddNode {
        protected_bdd!(ident, dd::bdd_one());
        protected_bdd!(curr);
        protected_bdd!(next);
        protected_bdd!(eq);
        for (&curr_idx, &next_idx) in self
            .curr_var_indices
            .iter()
            .zip(self.next_var_indices.iter())
        {
            curr.replace(dd::bdd_var(&self.mgr, curr_idx));
            next.replace(dd::bdd_var(&self.mgr, next_idx));
            eq.replace(dd::bdd_equals(curr.get(), next.get()));
            ident.set(dd::bdd_and(ident.get(), eq.get()));
        }
        ident.get()
    }

    /// Returns a cached BDD encoding `(curr == next)` over all state bits.
    pub fn get_curr_next_identity_bdd(&mut self) -> BddNode {
        if let Some(identity) = self.curr_next_identity.get() {
            return identity.get();
        }

        let identity = self.build_identity_transition_bdd();
        self.curr_next_identity
            .set(ProtectedBddSlot::new(identity))
            .expect("Current/next identity BDD should only be set once");
        identity
    }

    /// Builds the initial-state BDD over current-state variables.
    ///
    /// Analysis already guarantees folded literal inits and in-range values.
    fn build_init_bdd(&self, modules: &[Module], info: &BasicModelInfo) -> BddNode {
        protected_bdd!(init, dd::bdd_one());
        protected_bdd!(var_cube);

        for module in modules {
            for var_decl in &module.local_vars {
                let var_name = &var_decl.name;
                let (lo, hi) = info.var_bounds[var_name];
                let init_val = init_value(var_decl);
                assert!(init_val >= lo && init_val <= hi);

                let encoded = (init_val - lo) as usize;
                let curr_nodes = &self.curr_name_to_indices[var_name];
                var_cube.replace(dd::encode_index_bdd(&self.mgr, curr_nodes, encoded));
                init.set(dd::bdd_and(init.get(), var_cube.get()));
            }
        }

        debug_assert_eq!(
            dd::bdd_count_minterms(init.get(), self.curr_var_indices.len() as u32),
            1
        );

        init.get()
    }

    /// Returns the cached initial-state BDD, building it on first access.
    pub fn get_init_bdd(&mut self, modules: &[Module], info: &BasicModelInfo) -> BddNode {
        if let Some(init) = self.init.get() {
            return init.get();
        }

        let init = self.build_init_bdd(modules, info);
        self.init
            .set(ProtectedBddSlot::new(init))
            .expect("Initial-state BDD should only be set once");
        init
    }

    /// Stores the reachable-state BDD (may only be called once).
    pub fn set_reachable_bdd(&mut self, reachable: BddNode) {
        assert!(
            self.reachable.get().is_none(),
            "Reachable states should only be set once"
        );
        self.reachable
            .set(ProtectedBddSlot::new(reachable))
            .expect("Reachable states should only be set once");
    }

    /// Returns the cached reachable-state BDD.
    pub fn get_reachable_bdd(&self) -> BddNode {
        self.reachable
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Reachable states should be computed by now")
    }
}

impl Default for SymbolicStateSpace {
    fn default() -> Self {
        Self::new()
    }
}
