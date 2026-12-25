//! Symbolic Concurrent Stochastic Game (CSG) decision-diagram container.
//!
//! Stores the transition ADD `T(s, a_1, ..., a_n, s')`, its 0-1 support BDD
//! `T_01(s, a, s')`, and availability BDD `Avail(s, a) = Exists s'. T_01(s, a, s')`,
//! with interleaved `(curr, next)` state variables ordered ABOVE per-player action
//! variables `Act_0 .. Act_{n-1}` (required by the hybrid symbolic minimax solver),
//! embedding [`crate::symbolic_state_space::SymbolicStateSpace`] via `Deref`/`DerefMut`.

use std::cell::OnceCell;
use std::ops::{Deref, DerefMut};

use tracing::warn;

use crate::analyze::CSGModelInfo;
use crate::ast::CSGAst;
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::{ProtectedAddSlot, ProtectedBddSlot, ProtectedVarSetSlot};
use crate::dd_manager::{AddNode, BDDVAR, BddNode, VarSet};
use crate::protected_bdd;
use crate::symbolic_state_space::SymbolicStateSpace;

/// Symbolic CSG representation storing the transition ADD `T(s, a, s')`,
/// its 0-1 support `T_01(s, a, s')`, and joint action availability `Avail(s, a)`.
pub struct SymbolicCSG {
    /// Owned CSG model AST.
    pub ast: CSGAst,

    /// Owned CSG semantic analysis metadata.
    pub info: CSGModelInfo,

    /// Per-player action DD variable indices `Act_p` (allocated AFTER state vars).
    pub player_act_var_indices: Vec<Vec<BDDVAR>>,
    /// Per-player Sylvan variable sets over `Act_p`.
    player_act_var_sets: Vec<ProtectedVarSetSlot>,
    /// All action DD variable indices in strictly increasing DD level order.
    pub all_act_var_indices: Vec<BDDVAR>,
    /// Sylvan variable set over `Union_p Act_p`.
    all_act_var_set: ProtectedVarSetSlot,

    /// Transition ADD `T(s, a_1, ..., a_n, s')` in `[0, 1]`.
    transitions: ProtectedAddSlot,

    /// Per-reward-structure state reward ADDs `R^r_state(s)` (masked to `reachable`).
    state_rewards: Vec<ProtectedAddSlot>,

    /// Per-reward-structure transition reward ADDs `R^r_trans(s, a)` (masked to `avail`).
    trans_rewards: Vec<ProtectedAddSlot>,

    // == Derived after reachability filtering ==
    /// 0-1 BDD support `T_01(s, a, s') = (T(s, a, s') > 0)`.
    transitions_01: OnceCell<ProtectedBddSlot>,

    /// Joint action availability `Avail(s, a) = Exists s'. T_01(s, a, s')`.
    avail: OnceCell<ProtectedBddSlot>,

    /// Shared DD manager, state-variable encoding, and cached state-space BDDs.
    ///
    /// IMPORTANT: Must remain the LAST field so all `Protected*Slot` roots on
    /// `SymbolicCSG` unprotect before `state.mgr` releases `sylvan_api_mutex`.
    pub(crate) state: SymbolicStateSpace,
}

impl Deref for SymbolicCSG {
    type Target = SymbolicStateSpace;

    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

impl DerefMut for SymbolicCSG {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

impl SymbolicCSG {
    /// Creates an empty symbolic CSG and allocates base roots.
    pub fn new(ast: CSGAst, info: CSGModelInfo) -> Self {
        // Construct `state` first so `DDManager` acquires `sylvan_api_mutex`
        // before creating any `Protected*Slot` roots.
        let state = SymbolicStateSpace::new();
        Self {
            ast,
            info,
            player_act_var_indices: Vec::new(),
            player_act_var_sets: Vec::new(),
            all_act_var_indices: Vec::new(),
            all_act_var_set: ProtectedVarSetSlot::default(),
            transitions: ProtectedAddSlot::default(),
            state_rewards: Vec::new(),
            trans_rewards: Vec::new(),
            transitions_01: OnceCell::new(),
            avail: OnceCell::new(),
            state,
        }
    }

    /// Returns the transition ADD `T(s, a, s')`.
    #[inline]
    pub fn transitions(&self) -> AddNode {
        self.transitions.get()
    }

    /// Replaces the protected transition ADD `T(s, a, s')`.
    #[inline]
    pub(crate) fn set_transitions(&mut self, transitions: AddNode) {
        self.transitions.set(transitions);
    }

    /// Number of reward structures defined on this CSG.
    #[inline]
    pub fn num_reward_structs(&self) -> usize {
        self.state_rewards.len()
    }

    /// Returns the state reward ADD `R^idx_state(s)` for reward structure `idx`.
    #[inline]
    pub fn state_rewards(&self, idx: usize) -> AddNode {
        self.state_rewards[idx].get()
    }

    /// Returns the transition reward ADD `R^idx_trans(s, a)` for reward structure `idx`.
    #[inline]
    pub fn trans_rewards(&self, idx: usize) -> AddNode {
        self.trans_rewards[idx].get()
    }

    /// Replaces the protected per-structure state and transition reward ADDs.
    pub(crate) fn set_rewards(
        &mut self,
        state_rewards: Vec<ProtectedAddSlot>,
        trans_rewards: Vec<ProtectedAddSlot>,
    ) {
        assert_eq!(
            state_rewards.len(),
            trans_rewards.len(),
            "state and transition reward structure counts must match"
        );
        self.state_rewards = state_rewards;
        self.trans_rewards = trans_rewards;
    }

    /// Returns the Sylvan variable set over player `player`'s action variables `Act_p`.
    #[inline]
    pub fn player_act_var_set(&self, player: usize) -> VarSet {
        self.player_act_var_sets[player].get()
    }

    /// Replaces the protected per-player action variable sets.
    pub(crate) fn set_player_act_var_sets(&mut self, sets: Vec<VarSet>) {
        self.player_act_var_sets = sets.into_iter().map(ProtectedVarSetSlot::new).collect();
    }

    /// Returns the Sylvan variable set over all action variables `Union_p Act_p`.
    #[inline]
    pub fn all_act_var_set(&self) -> VarSet {
        self.all_act_var_set.get()
    }

    /// Replaces the protected variable set over all action variables.
    #[inline]
    pub(crate) fn set_all_act_var_set(&mut self, set: VarSet) {
        self.all_act_var_set.set(set);
    }

    /// Lowest DD variable index belonging to any player's action encoding (`None` if no action vars).
    #[inline]
    pub fn first_act_var(&self) -> Option<BDDVAR> {
        self.all_act_var_indices.first().copied()
    }

    /// Returns a shared reference to the underlying symbolic state space.
    #[inline]
    pub fn state(&self) -> &SymbolicStateSpace {
        &self.state
    }

    /// Total number of action DD variables across all players.
    pub fn act_variable_count(&self) -> u32 {
        self.all_act_var_indices.len() as u32
    }

    /// Total number of DD variables used (`curr + next + actions`).
    pub fn total_variable_count(&self) -> u32 {
        let (curr, next) = self.state.state_variable_counts();
        curr + next + self.act_variable_count()
    }

    /// Number of available `(state, joint-action)` tuples across all reachable states.
    pub fn available_choice_count(&self) -> u64 {
        dd::bdd_count_minterms(
            self.get_avail(),
            self.state.curr_var_indices.len() as u32 + self.act_variable_count(),
        )
    }

    /// Returns the cached initial-state BDD, building it on first access.
    pub fn get_init_bdd(&mut self) -> BddNode {
        self.state.get_init_bdd(&self.ast.modules, &self.info)
    }

    /// Stores the reachable-state BDD, masks unreachable transitions to zero,
    /// and computes `transitions_01` and `avail`.
    pub fn set_reachable_and_filter(&mut self, reachable: BddNode) {
        assert!(
            self.transitions_01.get().is_none(),
            "Transitions 0-1 should be set based on reachable states"
        );
        assert!(
            self.avail.get().is_none(),
            "Availability BDD should be set based on reachable states"
        );
        self.state.set_reachable_bdd(reachable);

        // Mask transitions to reachable current states (zeros unreachable & illegitimate states).
        let old_transitions = self.transitions.get();
        self.transitions
            .set(dd::add_mask(old_transitions, reachable));

        // Filtered 0-1 support T_01(s, a, s') = (T(s, a, s') > 0).
        protected_bdd!(filtered_01, dd::add_to_bdd(self.transitions.get()));

        // Joint action availability Avail(s, a) = Exists s'. T_01(s, a, s').
        protected_bdd!(
            avail_bdd,
            dd::bdd_exists_abstract(filtered_01.get(), self.state.next_var_set())
        );

        // Because idle actions are encoded per player, every reachable state should
        // have at least one available joint action.
        protected_bdd!(
            has_avail_action,
            dd::bdd_exists_abstract(avail_bdd.get(), self.all_act_var_set.get())
        );
        if has_avail_action.get() != reachable {
            protected_bdd!(not_has, dd::bdd_not(has_avail_action.get()));
            protected_bdd!(dead_end, dd::bdd_and(reachable, not_has.get()));
            let dead_count =
                dd::bdd_count_minterms(dead_end.get(), self.state.curr_var_indices.len() as u32);
            warn!(
                "CSG has {} reachable state(s) with no available joint action",
                dead_count
            );
            debug_assert_eq!(
                has_avail_action.get(),
                reachable,
                "CSG should be deadlock-free via per-player idle actions"
            );
        }

        self.transitions_01
            .set(ProtectedBddSlot::new(filtered_01.get()))
            .expect("Transitions 0-1 should only be set once");
        self.avail
            .set(ProtectedBddSlot::new(avail_bdd.get()))
            .expect("Availability BDD should only be set once");

        // Mask state rewards to reachable states and transition rewards to available (s, a) pairs.
        for (idx, slot) in self.state_rewards.iter_mut().enumerate() {
            let filtered = dd::add_mask(slot.get(), reachable);
            slot.set(filtered);
            let stats = dd::add_leaf_stats(slot.get());
            assert!(
                !stats.has_non_finite,
                "CSG state reward structure #{} contains non-finite values on reachable states",
                idx + 1
            );
        }
        for (idx, slot) in self.trans_rewards.iter_mut().enumerate() {
            let filtered = dd::add_mask(slot.get(), avail_bdd.get());
            slot.set(filtered);
            let stats = dd::add_leaf_stats(slot.get());
            assert!(
                !stats.has_non_finite,
                "CSG transition reward structure #{} contains non-finite values on available actions",
                idx + 1
            );
        }
    }

    /// Returns the cached filtered 0-1 transition relation `T_01(s, a, s')`.
    pub fn get_transitions_01(&self) -> BddNode {
        self.transitions_01
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Transitions 0-1 should be set based on reachable states")
    }

    /// Returns the cached joint action availability BDD `Avail(s, a)`.
    pub fn get_avail(&self) -> BddNode {
        self.avail
            .get()
            .map(ProtectedBddSlot::get)
            .expect("Availability BDD should be set based on reachable states")
    }

    /// Human-readable summary of CSG players, variables, and transition statistics.
    pub fn describe(&mut self) -> Vec<String> {
        let mut desc = Vec::new();
        desc.push("Players and action variables:\n".into());
        for (p, player_name) in self.info.player_names.iter().enumerate() {
            desc.push(format!(
                "  player {} ({}): modules {:?}, actions {:?}, act vars {:?}\n",
                p + 1,
                player_name,
                self.info.player_modules[p],
                self.info.player_actions[p],
                self.player_act_var_indices[p]
            ));
        }
        if !self.info.non_player_modules.is_empty() {
            desc.push(format!(
                "Non-player modules: {:?}\n",
                self.info.non_player_modules
            ));
        }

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
            "Availability BDD node ID: {:?}\n",
            self.avail.get().map(ProtectedBddSlot::get)
        ));

        let stats = dd::add_stats(self.transitions.get(), self.total_variable_count());
        desc.push(format!(
            "Reachable states: {}, Available (state, action) tuples: {}, Num Nodes ADD: {}, Num Terminals: {}, Transitions(minterms): {}\n",
            self.state.reachable_state_count(),
            self.available_choice_count(),
            stats.node_count,
            stats.terminal_count,
            stats.minterms
        ));
        if !self.info.reward_struct_names.is_empty() {
            let names: Vec<String> = self
                .info
                .reward_struct_names
                .iter()
                .enumerate()
                .map(|(i, n)| match n {
                    Some(name) => format!("\"{name}\""),
                    None => format!("#{}", i + 1),
                })
                .collect();
            desc.push(format!(
                "Reward structures ({}): {:?}\n",
                names.len(),
                names
            ));
        }
        desc
    }
}
