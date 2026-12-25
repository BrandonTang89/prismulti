//! Symbolic probabilistic model checking for DTMCs, MDPs, and CSGs.
//!
//! Supported path properties:
//! - `X phi`
//! - `phi1 U<=k phi2` / `F<=k phi`
//! - `phi1 U phi2` / `F phi`
//! - `phi1 R<=k phi2` / `G<=k phi`
//! - `phi1 R phi2` / `G phi`
//!
//! Each checker computes an ADD mapping every reachable state to its probability,
//! then evaluates that ADD at the unique initial state.

pub mod csg;
pub mod dtmc;
pub mod mdp;
pub mod minimax;

pub use csg::{
    evaluate_csg_property_add_with_config, evaluate_csg_property_at_initial_state,
    evaluate_csg_property_at_initial_state_with_config,
};
pub use dtmc::{
    evaluate_property_add_with_config, evaluate_property_at_initial_state,
    evaluate_property_at_initial_state_with_config,
};
pub use mdp::{
    evaluate_mdp_property_add_with_config, evaluate_mdp_property_at_initial_state,
    evaluate_mdp_property_at_initial_state_with_config,
};

use anyhow::{Result, bail};
use tracing::trace;

use crate::analyze::BasicModelInfo;
use crate::ast::{Expr, UnOp};
use crate::constr_symbolic::translate_expr_in_state;
use crate::dd_manager::{AddNode, BddNode, dd};
use crate::symbolic_state_space::SymbolicStateSpace;
use crate::{protected_add, protected_bdd};

/// Multiplier applied to `dd::epsilon()` for post-solve invariant checks to absorb
/// floating-point rounding on top of the solver's sup-norm convergence bound.
pub(crate) const INVARIANT_TOLERANCE_MULTIPLIER: f64 = 10.0;

/// Runtime configuration for symbolic model checking.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckConfig {
    /// Apply Coudert-Madre `(MT)BDD` `restrict` optimizations inside hot loops.
    pub use_restrict: bool,
    /// Verify post-solve Bellman residuals and state-partition invariants.
    pub check_invariants: bool,
    /// Solve distinct matrix-game sub-ADD roots in parallel on Lace workers in CSG `hybridVal`.
    pub parallel_lp: bool,
    /// Sup-norm convergence tolerance for iterative solvers (default `dd::epsilon()` = `1e-10`).
    pub epsilon: f64,
}

impl Default for CheckConfig {
    fn default() -> Self {
        Self {
            use_restrict: true,
            check_invariants: cfg!(debug_assertions),
            parallel_lp: true,
            epsilon: dd::epsilon(),
        }
    }
}

/// Outcome of evaluating a parsed model-checking property at the initial state.
#[derive(Clone, Debug)]
pub enum PropertyEvaluation {
    /// Computed probability value at the unique initial state.
    Probability(f64),
    /// Computed expected reward value at the unique initial state (may be `f64::INFINITY`).
    Reward(f64),
    /// Property kind is parsed but not yet implemented.
    Unsupported(&'static str),
}

/// Converts a boolean state formula into a reachable current-state BDD.
pub(crate) fn state_formula_to_bdd(
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
    expr: &Expr,
) -> BddNode {
    trace!("Translating state formula to BDD: {}", expr);
    protected_add!(expr_add, translate_expr_in_state(expr, state, info));
    protected_bdd!(expr_bdd, dd::add_to_bdd(expr_add.get()));
    dd::bdd_and(expr_bdd.get(), state.get_reachable_bdd())
}

/// Evaluates a current-state ADD at the unique initial state by traversing the DD.
pub(crate) fn evaluate_add_in_initial_state(
    state: &SymbolicStateSpace,
    init: BddNode,
    values: AddNode,
) -> f64 {
    let inputs = dd::extract_leftmost_path_from_bdd(&state.mgr, init)
        .expect("initial-state BDD must be satisfiable");

    dd::add_eval_value(&state.mgr, values, &inputs)
}

/// Returns the AST negation `!expr`.
pub(crate) fn negate_expr(expr: &Expr) -> Expr {
    Expr::UnaryOp {
        op: UnOp::Not,
        operand: Box::new(expr.clone()),
    }
}

/// Extracts a non-negative integer step bound from a folded bound expression.
pub(crate) fn parse_non_negative_bound(k_expr: &Expr, kind: &str) -> Result<u32> {
    match k_expr {
        Expr::IntLit(v) if *v >= 0 => Ok(*v as u32),
        _ => bail!("{kind} bound must be a non-negative integer literal"),
    }
}
