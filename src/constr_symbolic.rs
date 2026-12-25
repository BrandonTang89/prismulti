//! Compositional symbolic construction of DTMC, MDP, and CSG decision diagrams.
//!
//! Translates a semantically analyzed [`crate::ast::DTMCAst`], [`crate::ast::MDPAst`],
//! or [`crate::ast::CSGAst`] into a [`crate::symbolic_dtmc::SymbolicDTMC`],
//! [`crate::symbolic_mdp::SymbolicMDP`], or [`crate::symbolic_csg::SymbolicCSG`],
//! allocating DD variables, building module transition ADDs, composing actions,
//! and running reachability filtering:
//! - [`build_symbolic_dtmc`]: builds 2D transition ADD `P(s, s')` with uniform action normalization.
//! - [`build_symbolic_mdp`]: allocates top-level nondeterministic bits `(A_sel, A_local)` above
//!   interleaved `(S, S')` state bits and builds the 3D transition ADD `T(s, a, s')` without
//!   uniform normalization.
//! - [`build_symbolic_csg`]: allocates interleaved `(S, S')` state bits ABOVE per-player action
//!   bits `Act_0 .. Act_{n-1}`, builds synchronous module ADDs with non-player identity and
//!   per-player idle transitions, and filters by reachability.

use std::collections::{HashMap, HashSet};

#[allow(unused_imports)]
use tracing::{debug, info, trace};

use crate::analyze::{BasicModelInfo, CSGModelInfo, DTMCModelInfo, MDPModelInfo};
use crate::ast::*;
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::{ProtectedAddSlot, ProtectedBddSlot};
use crate::dd_manager::{AddNode, BddNode};
use crate::protected_add;
use crate::protected_bdd;
use crate::reachability::{
    compute_reachable_and_filter, compute_reachable_and_filter_csg,
    compute_reachable_and_filter_mdp,
};
use crate::symbolic_csg::SymbolicCSG;
use crate::symbolic_dtmc::SymbolicDTMC;
use crate::symbolic_mdp::SymbolicMDP;
use crate::symbolic_state_space::SymbolicStateSpace;

/// Internal symbolic representation of a single command.
#[derive(Debug)]
struct SymbolicCommand {
    /// Referenced ADD for `guard * sum(prob_i * assignment_i)`.
    transition: ProtectedAddSlot,
}

/// Internal symbolic representation of a module.
#[derive(Debug)]
struct SymbolicModule {
    /// Referenced ADD identity relation for this module (`x' = x` for all locals).
    ident: ProtectedAddSlot,
    /// Referenced unlabeled (asynchronous) command transitions.
    async_commands: Vec<SymbolicCommand>,
    /// Referenced command transitions grouped by explicit action label.
    commands_by_action: HashMap<String, Vec<SymbolicCommand>>,
}

/// Number of bits required to distinguish `count` choices (`0` when `count <= 1`).
fn bits_needed(count: usize) -> usize {
    if count <= 1 {
        0
    } else {
        (count - 1).ilog2() as usize + 1
    }
}

/// Return ADD encoding of variable value (`curr` or `next`) with lower-bound offset.
fn get_variable_encoding(
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
    var_name: &str,
    primed: bool,
) -> AddNode {
    let (lo, _) = info
        .var_bounds
        .get(var_name)
        .unwrap_or_else(|| panic!("Variable '{}' not found in model info", var_name));

    protected_add!(offset_add, dd::add_const(*lo as f64));
    let variable_nodes = if primed {
        state.next_name_to_indices[var_name].clone()
    } else {
        state.curr_name_to_indices[var_name].clone()
    };
    protected_add!(encoding, dd::get_encoding(&mut state.mgr, &variable_nodes));
    dd::add_plus(encoding.get(), offset_add.get())
}

/// Extracts an exact integer constant from a folded AST literal (or negated literal).
fn exact_int_lit(expr: &Expr) -> Option<i64> {
    match expr {
        Expr::IntLit(v) => Some(*v as i64),
        Expr::FloatLit(f)
            if f.is_finite()
                && f.fract() == 0.0
                && *f >= (i32::MIN as f64)
                && *f <= (i32::MAX as f64) =>
        {
            Some(*f as i64)
        }
        Expr::UnaryOp {
            op: UnOp::Neg,
            operand,
        } => exact_int_lit(operand).and_then(i64::checked_neg),
        _ => None,
    }
}

/// Fast-path bitwise BDD translation for `var <cmp> const` (or `const <cmp> var`),
/// avoiding `O(2^n)`-leaf ADD construction on wide integer variables.
fn try_translate_var_const_cmp(
    lhs: &Expr,
    op: &BinOp,
    rhs: &Expr,
    state: &SymbolicStateSpace,
    info: &BasicModelInfo,
) -> Option<BddNode> {
    let (var_name, primed, cmp, rhs_val) = match (lhs, rhs) {
        (Expr::Ident(name), other) => (name.as_str(), false, op.clone(), exact_int_lit(other)?),
        (Expr::PrimedIdent(name), other) => {
            (name.as_str(), true, op.clone(), exact_int_lit(other)?)
        }
        (other, Expr::Ident(name)) => {
            let flipped = match op {
                BinOp::Eq => BinOp::Eq,
                BinOp::Neq => BinOp::Neq,
                BinOp::Lt => BinOp::Gt,
                BinOp::Leq => BinOp::Geq,
                BinOp::Gt => BinOp::Lt,
                BinOp::Geq => BinOp::Leq,
                _ => return None,
            };
            (name.as_str(), false, flipped, exact_int_lit(other)?)
        }
        (other, Expr::PrimedIdent(name)) => {
            let flipped = match op {
                BinOp::Eq => BinOp::Eq,
                BinOp::Neq => BinOp::Neq,
                BinOp::Lt => BinOp::Gt,
                BinOp::Leq => BinOp::Geq,
                BinOp::Gt => BinOp::Lt,
                BinOp::Geq => BinOp::Leq,
                _ => return None,
            };
            (name.as_str(), true, flipped, exact_int_lit(other)?)
        }
        _ => return None,
    };

    let &(lo, _) = info.var_bounds.get(var_name)?;
    let vars = if primed {
        state.next_name_to_indices.get(var_name)?
    } else {
        state.curr_name_to_indices.get(var_name)?
    };
    let offset = rhs_val - (lo as i64);
    let n = vars.len();

    let bdd = match cmp {
        BinOp::Eq => {
            if offset < 0 || (n < 63 && offset >= (1i64 << n)) {
                dd::bdd_zero()
            } else {
                dd::encode_index_bdd(&state.mgr, vars, offset as usize)
            }
        }
        BinOp::Neq => {
            if offset < 0 || (n < 63 && offset >= (1i64 << n)) {
                dd::bdd_one()
            } else {
                protected_bdd!(eq, dd::encode_index_bdd(&state.mgr, vars, offset as usize));
                dd::bdd_not(eq.get())
            }
        }
        BinOp::Leq => dd::encode_le_bdd(&state.mgr, vars, offset),
        BinOp::Lt => dd::encode_le_bdd(&state.mgr, vars, offset - 1),
        BinOp::Gt => {
            protected_bdd!(le, dd::encode_le_bdd(&state.mgr, vars, offset));
            dd::bdd_not(le.get())
        }
        BinOp::Geq => {
            protected_bdd!(lt, dd::encode_le_bdd(&state.mgr, vars, offset - 1));
            dd::bdd_not(lt.get())
        }
        _ => return None,
    };
    Some(bdd)
}

/// Fast-path bitwise BDD translation for `(v' = v)`, `(v' = v + c)`, and `(v' = v - c)`.
fn try_translate_var_shift_eq(
    lhs: &Expr,
    op: &BinOp,
    rhs: &Expr,
    state: &SymbolicStateSpace,
) -> Option<BddNode> {
    if !matches!(op, BinOp::Eq) {
        return None;
    }
    let Expr::PrimedIdent(target) = lhs else {
        return None;
    };
    let delta: i64 = match rhs {
        Expr::Ident(src) if src == target => 0,
        Expr::BinOp {
            lhs: inner_l,
            op: BinOp::Plus,
            rhs: inner_r,
        } => match (inner_l.as_ref(), inner_r.as_ref()) {
            (Expr::Ident(src), other) if src == target => exact_int_lit(other)?,
            (other, Expr::Ident(src)) if src == target => exact_int_lit(other)?,
            _ => return None,
        },
        Expr::BinOp {
            lhs: inner_l,
            op: BinOp::Minus,
            rhs: inner_r,
        } => match (inner_l.as_ref(), inner_r.as_ref()) {
            (Expr::Ident(src), other) if src == target => exact_int_lit(other)?.checked_neg()?,
            _ => return None,
        },
        _ => return None,
    };

    let curr_vars = state.curr_name_to_indices.get(target)?;
    let next_vars = state.next_name_to_indices.get(target)?;
    Some(dd::encode_add_const_bdd(
        &state.mgr, curr_vars, next_vars, delta,
    ))
}

/// Translate an AST expression to a referenced ADD node using a shared state space.
pub fn translate_expr_in_state(
    expr: &Expr,
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> AddNode {
    match expr {
        Expr::IntLit(i) => dd::add_const(*i as f64),
        Expr::FloatLit(f) => dd::add_const(*f),
        Expr::BoolLit(b) => dd::add_const(if *b { 1.0 } else { 0.0 }),
        Expr::Ident(name) => get_variable_encoding(state, info, name, false),
        Expr::PrimedIdent(name) => get_variable_encoding(state, info, name, true),
        Expr::LabelRef(name) => {
            panic!(
                "Unresolved label reference should not reach symbolic translation: \"{}\"",
                name
            )
        }
        Expr::UnaryOp { op, operand } => {
            protected_add!(value, translate_expr_in_state(operand, state, info));
            match op {
                UnOp::Not => {
                    protected_add!(one, dd::add_const(1.0));
                    dd::add_minus(one.get(), value.get())
                }
                UnOp::Neg => {
                    protected_add!(zero, dd::add_const(0.0));
                    dd::add_minus(zero.get(), value.get())
                }
            }
        }
        Expr::BinOp { lhs, op, rhs } => {
            if matches!(
                op,
                BinOp::Eq | BinOp::Neq | BinOp::Lt | BinOp::Leq | BinOp::Gt | BinOp::Geq
            ) {
                if let Some(bdd) = try_translate_var_const_cmp(lhs, op, rhs, state, info) {
                    protected_bdd!(cmp_bdd, bdd);
                    return dd::bdd_to_add(cmp_bdd.get());
                }
                if let Some(bdd) = try_translate_var_shift_eq(lhs, op, rhs, state) {
                    protected_bdd!(shift_bdd, bdd);
                    return dd::bdd_to_add(shift_bdd.get());
                }
            }
            protected_add!(left, translate_expr_in_state(lhs, state, info));
            protected_add!(right, translate_expr_in_state(rhs, state, info));
            match op {
                BinOp::Plus => dd::add_plus(left.get(), right.get()),
                BinOp::Minus => dd::add_minus(left.get(), right.get()),
                BinOp::Mul => dd::add_times(left.get(), right.get()),
                BinOp::Div => dd::add_divide(left.get(), right.get()),
                BinOp::Eq => {
                    protected_bdd!(bdd, dd::add_equals(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::Neq => {
                    protected_bdd!(bdd, dd::add_nequals(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::Lt => {
                    protected_bdd!(bdd, dd::add_less_than(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::Leq => {
                    protected_bdd!(bdd, dd::add_less_or_equal(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::Gt => {
                    protected_bdd!(bdd, dd::add_greater_than(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::Geq => {
                    protected_bdd!(bdd, dd::add_greater_or_equal(left.get(), right.get()));
                    dd::bdd_to_add(bdd.get())
                }
                BinOp::And => dd::add_times(left.get(), right.get()),
                BinOp::Or => {
                    protected_bdd!(add01_left, dd::add_to_bdd(left.get()));
                    protected_bdd!(add01_right, dd::add_to_bdd(right.get()));
                    protected_bdd!(bdd_or, dd::bdd_or(add01_left.get(), add01_right.get()));
                    dd::bdd_to_add(bdd_or.get())
                }
            }
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            protected_add!(cond_expr, translate_expr_in_state(cond, state, info));
            protected_bdd!(cond_add, dd::add_to_bdd(cond_expr.get()));
            protected_add!(then_add, translate_expr_in_state(then_branch, state, info));
            protected_add!(else_add, translate_expr_in_state(else_branch, state, info));
            dd::add_ite(cond_add.get(), then_add.get(), else_add.get())
        }
        Expr::FuncCall { func, args } => match func {
            BuiltinFunc::Min => {
                assert!(args.len() >= 2, "min requires at least 2 arguments");
                protected_add!(acc, translate_expr_in_state(&args[0], state, info));
                protected_add!(next_arg);
                for arg in &args[1..] {
                    next_arg.replace(translate_expr_in_state(arg, state, info));
                    acc.set(dd::add_min(acc.get(), next_arg.get()));
                }
                acc.get()
            }
            BuiltinFunc::Max => {
                assert!(args.len() >= 2, "max requires at least 2 arguments");
                protected_add!(acc, translate_expr_in_state(&args[0], state, info));
                protected_add!(next_arg);
                for arg in &args[1..] {
                    next_arg.replace(translate_expr_in_state(arg, state, info));
                    acc.set(dd::add_max(acc.get(), next_arg.get()));
                }
                acc.get()
            }
            BuiltinFunc::Pow => {
                assert_eq!(args.len(), 2, "pow requires 2 arguments");
                protected_add!(base, translate_expr_in_state(&args[0], state, info));
                protected_add!(exp, translate_expr_in_state(&args[1], state, info));
                dd::add_pow(base.get(), exp.get())
            }
            BuiltinFunc::Floor => {
                assert_eq!(args.len(), 1, "floor requires 1 argument");
                protected_add!(val, translate_expr_in_state(&args[0], state, info));
                dd::add_floor(val.get())
            }
            BuiltinFunc::Mod => {
                assert_eq!(args.len(), 2, "mod requires 2 arguments");
                protected_add!(lhs, translate_expr_in_state(&args[0], state, info));
                protected_add!(rhs, translate_expr_in_state(&args[1], state, info));
                dd::add_mod(lhs.get(), rhs.get())
            }
        },
    }
}

/// Translate an AST expression to a referenced ADD node for a symbolic DTMC.
///
/// This is shared by symbolic construction and symbolic property checking to
/// keep state-formula semantics consistent.
pub fn translate_expr(expr: &Expr, dtmc: &mut SymbolicDTMC) -> AddNode {
    translate_expr_in_state(expr, &mut dtmc.state, &dtmc.info)
}

/// If expression is of the form `(x' = ...)`, return `x`.
fn get_assign_target(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::BinOp {
            lhs, op: BinOp::Eq, ..
        } => match &**lhs {
            Expr::PrimedIdent(name) => Some(name.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// Translate one probabilistic update branch.
///
/// Adds stutter constraints for module-local variables that are not explicitly
/// assigned in the branch.
fn translate_update(
    update: &ProbUpdate,
    module_local_vars: &[String],
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> AddNode {
    protected_add!(prob, translate_expr_in_state(&update.prob, state, info));

    let assigned_vars: HashSet<String> = update
        .assignments
        .iter()
        .filter_map(|assignment| get_assign_target(assignment).map(|name| name.to_string()))
        .collect();

    protected_add!(assign, dd::add_const(1.0));
    for assignment in &update.assignments {
        protected_add!(
            symbolic_update,
            translate_expr_in_state(assignment, state, info)
        );
        assign.set(dd::add_times(assign.get(), symbolic_update.get()));
    }

    protected_bdd!(curr_var);
    protected_bdd!(next_var);
    protected_bdd!(eq);
    protected_add!(eq_add);
    for var_name in module_local_vars {
        if assigned_vars.contains(var_name) {
            continue;
        }
        let curr_nodes = state.curr_name_to_indices[var_name].clone();
        let next_nodes = state.next_name_to_indices[var_name].clone();
        for (curr, next) in curr_nodes.into_iter().zip(next_nodes) {
            curr_var.replace(dd::bdd_var(&state.mgr, curr));
            next_var.replace(dd::bdd_var(&state.mgr, next));
            eq.replace(dd::bdd_equals(curr_var.get(), next_var.get()));
            eq_add.replace(dd::bdd_to_add(eq.get()));
            assign.set(dd::add_times(assign.get(), eq_add.get()));
        }
    }

    dd::add_times(prob.get(), assign.get())
}

/// Translate one command: `guard * (sum updates)`.
fn translate_command(
    cmd: &Command,
    module_local_vars: &[String],
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> SymbolicCommand {
    protected_add!(cmd_guard, translate_expr_in_state(&cmd.guard, state, info));

    protected_add!(updates_sum, dd::add_zero());
    for update in &cmd.updates {
        protected_add!(
            symbolic_update,
            translate_update(update, module_local_vars, state, info)
        );
        updates_sum.set(dd::add_plus(updates_sum.get(), symbolic_update.get()));
    }
    let transition = dd::add_times(cmd_guard.get(), updates_sum.get());
    SymbolicCommand {
        transition: ProtectedAddSlot::new(transition),
    }
}

/// Translate one module into identity, asynchronous commands, and per-action commands.
fn translate_module(
    module: &Module,
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> SymbolicModule {
    let module_local_vars = module
        .local_vars
        .iter()
        .map(|v| v.name.clone())
        .collect::<Vec<_>>();

    protected_bdd!(ident, dd::bdd_one());
    protected_bdd!(curr_var);
    protected_bdd!(next_var);
    protected_bdd!(eq);
    for var_name in module.local_vars.iter().map(|v| &v.name) {
        let curr_nodes = state.curr_name_to_indices[var_name].clone();
        let next_nodes = state.next_name_to_indices[var_name].clone();
        for (curr, next) in curr_nodes.into_iter().zip(next_nodes) {
            curr_var.replace(dd::bdd_var(&state.mgr, curr));
            next_var.replace(dd::bdd_var(&state.mgr, next));
            eq.replace(dd::bdd_equals(curr_var.get(), next_var.get()));
            ident.set(dd::bdd_and(ident.get(), eq.get()));
        }
    }
    let ident = ProtectedAddSlot::new(dd::bdd_to_add(ident.get()));

    let mut async_commands = Vec::new();
    let mut commands_by_action: HashMap<String, Vec<SymbolicCommand>> = HashMap::new();
    for cmd in &module.commands {
        let symbolic_cmd = translate_command(cmd, &module_local_vars, state, info);
        match cmd.labels.as_slice() {
            [] => async_commands.push(symbolic_cmd),
            [act] => commands_by_action
                .entry(act.clone())
                .or_default()
                .push(symbolic_cmd),
            _ => panic!("Models should have at most one label per command after analysis"),
        }
    }

    SymbolicModule {
        ident,
        async_commands,
        commands_by_action,
    }
}

/// Translate every module to symbolic form.
fn translate_modules(
    modules: &[Module],
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> HashMap<String, SymbolicModule> {
    modules
        .iter()
        .map(|module| (module.name.clone(), translate_module(module, state, info)))
        .collect()
}

/// Build and normalize the global DTMC transition ADD.
fn translate_dtmc(dtmc: &mut SymbolicDTMC) {
    let modules = dtmc.ast.modules.clone();
    let symbolic_modules = translate_modules(&modules, &mut dtmc.state, &dtmc.info);

    protected_add!(transitions, dd::add_zero());
    for act in &dtmc.info.explicit_actions {
        let act_modules = &dtmc.info.modules_of_act[act];
        trace!("Action '{}' is part of {:?}", act, act_modules);
        protected_add!(act_trans, dd::add_const(1.0));

        for module_name in dtmc.ast.modules.iter().map(|m| &m.name) {
            if act_modules.contains(module_name) {
                protected_add!(act_mod_trans, dd::add_zero());
                for cmd in &symbolic_modules[module_name].commands_by_action[act] {
                    act_mod_trans.set(dd::add_plus(act_mod_trans.get(), cmd.transition.get()));
                }
                act_trans.set(dd::add_times(act_trans.get(), act_mod_trans.get()));
            } else {
                act_trans.set(dd::add_times(
                    act_trans.get(),
                    symbolic_modules[module_name].ident.get(),
                ));
            }
        }

        transitions.set(dd::add_plus(transitions.get(), act_trans.get()));
    }

    // Unlabeled (asynchronous) commands: only the owning module transitions; all others stutter.
    for module_name in dtmc.ast.modules.iter().map(|m| &m.name) {
        let async_cmds = &symbolic_modules[module_name].async_commands;
        if async_cmds.is_empty() {
            continue;
        }
        protected_add!(mod_trans, dd::add_zero());
        for cmd in async_cmds {
            mod_trans.set(dd::add_plus(mod_trans.get(), cmd.transition.get()));
        }
        for other_name in dtmc.ast.modules.iter().map(|m| &m.name) {
            if other_name != module_name {
                mod_trans.set(dd::add_times(
                    mod_trans.get(),
                    symbolic_modules[other_name].ident.get(),
                ));
            }
        }
        transitions.set(dd::add_plus(transitions.get(), mod_trans.get()));
    }

    transitions.set(dd::unif(transitions.get(), dtmc.state.next_var_set()));
    dtmc.set_transitions(transitions.get());
}

/// Top-level symbolic DTMC construction pipeline.
pub fn build_symbolic_dtmc(ast: DTMCAst, model_info: DTMCModelInfo) -> SymbolicDTMC {
    let mut dtmc = SymbolicDTMC::new(ast, model_info);
    dtmc.state.allocate_state_vars(&dtmc.ast.modules);
    translate_dtmc(&mut dtmc);
    info!("Constructed transition ADD");
    compute_reachable_and_filter(&mut dtmc);
    dtmc
}

/// Allocate MDP DD variables: nondeterministic choice bits (`A_sel`, `A_local`)
/// at the top of the DD, followed by interleaved `(curr, next)` state bits.
fn allocate_mdp_dd_vars(mdp: &mut SymbolicMDP) {
    let num_explicit = mdp.info.explicit_actions.len();
    let async_modules: Vec<String> = mdp
        .info
        .async_modules()
        .into_iter()
        .map(str::to_string)
        .collect();
    let num_async = async_modules.len();

    let sel_bits = bits_needed(num_explicit + num_async);

    let max_async_local_bits = async_modules
        .iter()
        .map(|m| bits_needed(mdp.info.async_cmd_count(m)))
        .max()
        .unwrap_or(0);

    let max_explicit_local_bits = mdp
        .info
        .explicit_actions
        .iter()
        .map(|act| {
            mdp.info.modules_of_act[act]
                .iter()
                .map(|m| bits_needed(mdp.info.cmd_count_for_action(act, m)))
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0);

    let local_bits = max_async_local_bits.max(max_explicit_local_bits);

    let mut nd_sel_var_indices = Vec::with_capacity(sel_bits);
    for i in 0..sel_bits {
        let var = mdp.state.mgr.new_var();
        mdp.state.dd_var_names.insert(var, format!("nd_sel_{i}"));
        nd_sel_var_indices.push(var);
    }

    let mut nd_local_var_indices = Vec::with_capacity(local_bits);
    for i in 0..local_bits {
        let var = mdp.state.mgr.new_var();
        mdp.state.dd_var_names.insert(var, format!("nd_loc_{i}"));
        nd_local_var_indices.push(var);
    }

    let mut nd_var_indices = Vec::with_capacity(sel_bits + local_bits);
    nd_var_indices.extend_from_slice(&nd_sel_var_indices);
    nd_var_indices.extend_from_slice(&nd_local_var_indices);

    let nd_var_set = if nd_var_indices.is_empty() {
        dd::var_set_empty()
    } else {
        dd::var_set_from_indices(&nd_var_indices)
    };

    trace!(
        "Allocated MDP nondeterministic vars: sel {:?}, local {:?}",
        nd_sel_var_indices, nd_local_var_indices
    );

    mdp.nd_sel_var_indices = nd_sel_var_indices;
    mdp.nd_local_var_indices = nd_local_var_indices;
    mdp.nd_var_indices = nd_var_indices;
    mdp.set_nd_var_set(nd_var_set);

    // Allocate interleaved (curr, next) state variables below nondeterministic vars.
    mdp.state.allocate_state_vars(&mdp.ast.modules);
}

/// Build the 3D transition ADD slice for one mutually exclusive action group
/// (either an explicit action `a` or an asynchronous module's unlabeled commands).
fn build_mdp_action_group_trans<'a>(
    mdp: &SymbolicMDP,
    symbolic_modules: &'a HashMap<String, SymbolicModule>,
    sel_idx: usize,
    get_cmds: impl Fn(&str) -> Option<&'a [SymbolicCommand]>,
) -> AddNode {
    protected_add!(act_trans, dd::add_const(1.0));
    let mut local_offset = 0usize;

    for module_name in mdp.ast.modules.iter().map(|m| m.name.as_str()) {
        if let Some(cmds) = get_cmds(module_name) {
            let width = bits_needed(cmds.len());
            let slice = &mdp.nd_local_var_indices[local_offset..local_offset + width];
            local_offset += width;

            protected_add!(mod_trans, dd::add_zero());
            protected_bdd!(cmd_enc_bdd);
            protected_add!(cmd_enc_add);
            protected_add!(weighted_cmd);
            for (j, cmd) in cmds.iter().enumerate() {
                cmd_enc_bdd.replace(dd::encode_index_bdd(&mdp.state.mgr, slice, j));
                cmd_enc_add.replace(dd::bdd_to_add(cmd_enc_bdd.get()));
                weighted_cmd.replace(dd::add_times(cmd_enc_add.get(), cmd.transition.get()));
                mod_trans.set(dd::add_plus(mod_trans.get(), weighted_cmd.get()));
            }

            act_trans.set(dd::add_times(act_trans.get(), mod_trans.get()));
        } else {
            act_trans.set(dd::add_times(
                act_trans.get(),
                symbolic_modules[module_name].ident.get(),
            ));
        }
    }

    protected_bdd!(
        sel_bdd,
        dd::encode_index_bdd(&mdp.state.mgr, &mdp.nd_sel_var_indices, sel_idx)
    );
    protected_bdd!(
        unused_local_bdd,
        dd::encode_zero_bdd(&mdp.state.mgr, &mdp.nd_local_var_indices[local_offset..])
    );
    protected_bdd!(
        prefix_bdd,
        dd::bdd_and(sel_bdd.get(), unused_local_bdd.get())
    );
    protected_add!(prefix_add, dd::bdd_to_add(prefix_bdd.get()));

    dd::add_times(prefix_add.get(), act_trans.get())
}

/// Build the global 3D MDP transition ADD `T(s, a, s')` without `unif` normalization.
fn translate_mdp(mdp: &mut SymbolicMDP) {
    let modules = mdp.ast.modules.clone();
    let symbolic_modules = translate_modules(&modules, &mut mdp.state, &mdp.info);

    protected_add!(transitions, dd::add_zero());
    let mut sel_idx = 0usize;

    // Explicit actions (selectors 0 .. K-1).
    for act in &mdp.info.explicit_actions {
        trace!(
            "Encoding MDP explicit action '{}' (sel={}) with modules {:?}",
            act, sel_idx, mdp.info.modules_of_act[act]
        );
        protected_add!(
            group_trans,
            build_mdp_action_group_trans(mdp, &symbolic_modules, sel_idx, |module_name| {
                symbolic_modules[module_name]
                    .commands_by_action
                    .get(act)
                    .map(Vec::as_slice)
            })
        );
        transitions.set(dd::add_plus(transitions.get(), group_trans.get()));
        sel_idx += 1;
    }

    // Asynchronous unlabeled command groups per module (selectors K .. K+U-1).
    let async_modules: Vec<String> = mdp
        .info
        .async_modules()
        .into_iter()
        .map(str::to_string)
        .collect();
    for async_mod in &async_modules {
        trace!(
            "Encoding MDP async commands for module '{}' (sel={})",
            async_mod, sel_idx
        );
        protected_add!(
            group_trans,
            build_mdp_action_group_trans(mdp, &symbolic_modules, sel_idx, |module_name| {
                (module_name == async_mod.as_str())
                    .then(|| symbolic_modules[module_name].async_commands.as_slice())
            })
        );
        transitions.set(dd::add_plus(transitions.get(), group_trans.get()));
        sel_idx += 1;
    }

    mdp.set_transitions(transitions.get());
}

/// Top-level symbolic MDP construction pipeline.
pub fn build_symbolic_mdp(ast: MDPAst, model_info: MDPModelInfo) -> SymbolicMDP {
    let mut mdp = SymbolicMDP::new(ast, model_info);
    allocate_mdp_dd_vars(&mut mdp);
    translate_mdp(&mut mdp);
    info!("Constructed MDP transition ADD");
    compute_reachable_and_filter_mdp(&mut mdp);
    mdp
}

/// Allocate CSG DD variables: interleaved `(curr, next)` state bits at the TOP of
/// the DD, followed by per-player action bits `Act_0 .. Act_{n-1}` at the BOTTOM.
fn allocate_csg_dd_vars(csg: &mut SymbolicCSG) {
    // Allocate interleaved (curr, next) state variables FIRST so all action
    // variables sit strictly below state variables (required by hybridVal).
    csg.state.allocate_state_vars(&csg.ast.modules);

    let num_players = csg.info.num_players();
    let mut player_act_var_indices = Vec::with_capacity(num_players);
    let mut player_act_var_sets = Vec::with_capacity(num_players);
    let mut all_act_var_indices = Vec::new();

    for p in 0..num_players {
        // Player p has 1 (idle action at index 0) + explicit actions owned by p.
        let n_p = 1 + csg.info.player_actions[p].len();
        let num_bits = bits_needed(n_p);

        let mut p_indices = Vec::with_capacity(num_bits);
        for bit in 0..num_bits {
            let var = csg.state.mgr.new_var();
            csg.state
                .dd_var_names
                .insert(var, format!("{}_a{}", csg.info.player_names[p], bit));
            p_indices.push(var);
        }

        let p_var_set = if p_indices.is_empty() {
            dd::var_set_empty()
        } else {
            dd::var_set_from_indices(&p_indices)
        };

        all_act_var_indices.extend_from_slice(&p_indices);
        player_act_var_indices.push(p_indices);
        player_act_var_sets.push(p_var_set);
    }

    if let (Some(&max_state_var), Some(&min_act_var)) = (
        csg.state
            .curr_var_indices
            .iter()
            .chain(csg.state.next_var_indices.iter())
            .max(),
        all_act_var_indices.first(),
    ) {
        assert!(
            max_state_var < min_act_var,
            "CSG action variables must be ordered below all state variables ({} < {})",
            max_state_var,
            min_act_var
        );
    }

    let all_act_var_set = if all_act_var_indices.is_empty() {
        dd::var_set_empty()
    } else {
        dd::var_set_from_indices(&all_act_var_indices)
    };

    trace!(
        "Allocated CSG action vars per player: {:?}",
        player_act_var_indices
    );

    csg.player_act_var_indices = player_act_var_indices;
    csg.set_player_act_var_sets(player_act_var_sets);
    csg.all_act_var_indices = all_act_var_indices;
    csg.set_all_act_var_set(all_act_var_set);
}

/// Builds legitimate-range BDDs for non-power-of-two bounded integer variables:
/// returns `(all_curr_range_bdd, next_range_by_var)`.
fn build_var_range_bdds(
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> (ProtectedBddSlot, HashMap<String, ProtectedBddSlot>) {
    protected_bdd!(all_curr_range, dd::bdd_one());
    let mut next_range_by_var = HashMap::new();

    protected_bdd!(curr_valid);
    protected_bdd!(next_valid);

    for (var_name, &(lo, hi)) in &info.var_bounds {
        let range_size = (hi - lo + 1) as u64;
        if range_size.is_power_of_two() {
            continue;
        }
        let max_offset = (hi - lo) as i64;

        let curr_nodes = &state.curr_name_to_indices[var_name];
        curr_valid.replace(dd::encode_le_bdd(&state.mgr, curr_nodes, max_offset));
        all_curr_range.set(dd::bdd_and(all_curr_range.get(), curr_valid.get()));

        let next_nodes = &state.next_name_to_indices[var_name];
        next_valid.replace(dd::encode_le_bdd(&state.mgr, next_nodes, max_offset));
        next_range_by_var.insert(var_name.clone(), ProtectedBddSlot::new(next_valid.get()));
    }

    (
        ProtectedBddSlot::new(all_curr_range.get()),
        next_range_by_var,
    )
}

/// Builds the identity BDD `(v' == v)` over all local variables owned by `module`.
fn build_module_identity_bdd(module: &Module, state: &SymbolicStateSpace) -> BddNode {
    protected_bdd!(ident, dd::bdd_one());
    protected_bdd!(curr_var);
    protected_bdd!(next_var);
    protected_bdd!(eq);

    for var_name in module.local_vars.iter().map(|v| &v.name) {
        let curr_nodes = &state.curr_name_to_indices[var_name];
        let next_nodes = &state.next_name_to_indices[var_name];
        for (&curr, &next) in curr_nodes.iter().zip(next_nodes.iter()) {
            curr_var.replace(dd::bdd_var(&state.mgr, curr));
            next_var.replace(dd::bdd_var(&state.mgr, next));
            eq.replace(dd::bdd_equals(curr_var.get(), next_var.get()));
            ident.set(dd::bdd_and(ident.get(), eq.get()));
        }
    }

    ident.get()
}

/// Encodes a CSG command's action list `[a_1, ..., a_h]` as a BDD over player action bits.
///
/// An empty action list `[]` (in non-player modules) encodes `bdd_one()`.
fn encode_csg_action_list(csg: &SymbolicCSG, labels: &[String]) -> BddNode {
    protected_bdd!(alpha, dd::bdd_one());
    protected_bdd!(act_enc);

    for act in labels {
        let (owner, local_idx) = csg.info.action_owner_and_idx[act];
        act_enc.replace(dd::encode_index_bdd(
            &csg.state.mgr,
            &csg.player_act_var_indices[owner],
            local_idx,
        ));
        alpha.set(dd::bdd_and(alpha.get(), act_enc.get()));
    }

    alpha.get()
}

/// Translates one CSG probabilistic update branch under `guard_bdd`.
///
/// Masks probability expressions with `guard_bdd` (avoiding division-by-zero
/// leakage outside the guard), enforces valid next-state variable ranges, and
/// adds stutter constraints `(v' == v)` for unassigned module-local variables.
fn translate_csg_update(
    update: &ProbUpdate,
    guard_bdd: BddNode,
    module_local_vars: &[String],
    next_range_by_var: &HashMap<String, ProtectedBddSlot>,
    state: &mut SymbolicStateSpace,
    info: &BasicModelInfo,
) -> AddNode {
    protected_add!(prob_raw, translate_expr_in_state(&update.prob, state, info));
    protected_add!(prob, dd::add_mask(prob_raw.get(), guard_bdd));

    let mut assigned_vars: HashSet<String> = HashSet::new();
    protected_bdd!(assign_bdd, dd::bdd_one());
    protected_add!(sym_assign);
    protected_bdd!(sym_assign_bdd);

    for assignment in &update.assignments {
        sym_assign.replace(translate_expr_in_state(assignment, state, info));
        sym_assign_bdd.replace(dd::add_to_bdd(sym_assign.get()));
        assign_bdd.set(dd::bdd_and(assign_bdd.get(), sym_assign_bdd.get()));

        if let Some(target) = get_assign_target(assignment) {
            assigned_vars.insert(target.to_string());
            if let Some(range_bdd) = next_range_by_var.get(target) {
                assign_bdd.set(dd::bdd_and(assign_bdd.get(), range_bdd.get()));
            }
        }
    }

    protected_bdd!(curr_var);
    protected_bdd!(next_var);
    protected_bdd!(eq);
    for var_name in module_local_vars {
        if assigned_vars.contains(var_name) {
            continue;
        }
        let curr_nodes = state.curr_name_to_indices[var_name].clone();
        let next_nodes = state.next_name_to_indices[var_name].clone();
        for (curr, next) in curr_nodes.into_iter().zip(next_nodes) {
            curr_var.replace(dd::bdd_var(&state.mgr, curr));
            next_var.replace(dd::bdd_var(&state.mgr, next));
            eq.replace(dd::bdd_equals(curr_var.get(), next_var.get()));
            assign_bdd.set(dd::bdd_and(assign_bdd.get(), eq.get()));
        }
    }

    protected_add!(assign_add, dd::bdd_to_add(assign_bdd.get()));
    dd::add_times(prob.get(), assign_add.get())
}

/// Translates one CSG command, returning `(guard_bdd, active_bdd, kappa_add)`.
fn translate_csg_command(
    csg: &mut SymbolicCSG,
    cmd: &Command,
    module_local_vars: &[String],
    all_curr_range: BddNode,
    next_range_by_var: &HashMap<String, ProtectedBddSlot>,
) -> (ProtectedBddSlot, ProtectedBddSlot, ProtectedAddSlot) {
    protected_add!(
        raw_guard_add,
        translate_expr_in_state(&cmd.guard, &mut csg.state, &csg.info)
    );
    protected_bdd!(raw_guard_bdd, dd::add_to_bdd(raw_guard_add.get()));
    protected_bdd!(guard_bdd, dd::bdd_and(raw_guard_bdd.get(), all_curr_range));

    // Skip dead commands whose guards never hold on any legitimate state
    // (e.g., high backoff stages in parameterized models like `aloha_backoff3`).
    if guard_bdd.get() == dd::bdd_zero() {
        return (
            ProtectedBddSlot::new(dd::bdd_zero()),
            ProtectedBddSlot::new(dd::bdd_zero()),
            ProtectedAddSlot::new(dd::add_zero()),
        );
    }

    protected_bdd!(alpha_bdd, encode_csg_action_list(csg, &cmd.labels));
    protected_bdd!(active_bdd, dd::bdd_and(alpha_bdd.get(), guard_bdd.get()));

    protected_add!(updates_sum, dd::add_zero());
    protected_add!(sym_update);
    for update in &cmd.updates {
        sym_update.replace(translate_csg_update(
            update,
            guard_bdd.get(),
            module_local_vars,
            next_range_by_var,
            &mut csg.state,
            &csg.info,
        ));
        updates_sum.set(dd::add_plus(updates_sum.get(), sym_update.get()));
    }

    let kappa = dd::add_mask(updates_sum.get(), active_bdd.get());
    (
        ProtectedBddSlot::new(guard_bdd.get()),
        ProtectedBddSlot::new(active_bdd.get()),
        ProtectedAddSlot::new(kappa),
    )
}

/// Builds the global synchronous CSG transition ADD `T(s, a_1, ..., a_n, s')`
/// with non-player identity fallbacks and per-player idle transitions.
fn translate_csg(csg: &mut SymbolicCSG) {
    let modules = csg.ast.modules.clone();
    let (all_curr_range, next_range_by_var) = build_var_range_bdds(&mut csg.state, &csg.info);

    let num_players = csg.info.num_players();
    protected_add!(t_non_player, dd::add_const(1.0));
    let mut player_theta: Vec<ProtectedAddSlot> = (0..num_players)
        .map(|_| ProtectedAddSlot::new(dd::add_const(1.0)))
        .collect();
    let mut player_ident: Vec<ProtectedBddSlot> = (0..num_players)
        .map(|_| ProtectedBddSlot::new(dd::bdd_one()))
        .collect();
    let mut player_mod_avails: HashMap<String, HashMap<String, ProtectedBddSlot>> = HashMap::new();

    protected_bdd!(ident_bdd);
    protected_add!(theta);
    protected_bdd!(covered);
    protected_bdd!(not_covered);
    protected_bdd!(id_cond);
    protected_add!(kappa_id);
    protected_add!(mod_trans);

    for module in &modules {
        let owner = csg.info.player_of_module.get(&module.name).copied();
        let module_local_vars: Vec<String> =
            module.local_vars.iter().map(|v| v.name.clone()).collect();

        ident_bdd.replace(build_module_identity_bdd(module, &csg.state));
        theta.replace(dd::add_zero());
        covered.replace(dd::bdd_zero());
        let mut mod_avails: HashMap<String, ProtectedBddSlot> = HashMap::new();

        for cmd in &module.commands {
            let (cmd_guard, cmd_active, cmd_kappa) = translate_csg_command(
                csg,
                cmd,
                &module_local_vars,
                all_curr_range.get(),
                &next_range_by_var,
            );
            theta.set(dd::add_plus(theta.get(), cmd_kappa.get()));

            if owner.is_none() {
                covered.set(dd::bdd_or(covered.get(), cmd_active.get()));
            } else {
                let primary_act = &cmd.labels[0];
                if let Some(existing) = mod_avails.get_mut(primary_act) {
                    existing.set(dd::bdd_or(existing.get(), cmd_guard.get()));
                } else {
                    mod_avails.insert(primary_act.clone(), cmd_guard);
                }
            }
        }

        if let Some(p) = owner {
            let new_theta = dd::add_times(player_theta[p].get(), theta.get());
            player_theta[p].set(new_theta);
            let new_ident = dd::bdd_and(player_ident[p].get(), ident_bdd.get());
            player_ident[p].set(new_ident);
            player_mod_avails.insert(module.name.clone(), mod_avails);
        } else {
            not_covered.replace(dd::bdd_not(covered.get()));
            id_cond.replace(dd::bdd_and(not_covered.get(), ident_bdd.get()));
            kappa_id.replace(dd::bdd_to_add(id_cond.get()));
            mod_trans.replace(dd::add_plus(theta.get(), kappa_id.get()));
            t_non_player.set(dd::add_times(t_non_player.get(), mod_trans.get()));
        }
    }

    protected_add!(transitions, t_non_player.get());
    protected_bdd!(stuck_p);
    protected_bdd!(act_avail_all);
    protected_bdd!(not_avail);
    protected_bdd!(idle_alpha);
    protected_bdd!(idle_bdd);
    protected_add!(idle_add);
    protected_add!(t_p);

    for p in 0..num_players {
        // Stuck_p = AND_{a in A_p \ {idle}} !(AND_{M in Modules_p} Available_{p, a}^M)
        stuck_p.replace(dd::bdd_one());
        for act_name in &csg.info.player_actions[p] {
            act_avail_all.replace(dd::bdd_one());
            for mod_name in &csg.info.player_modules[p] {
                let mod_avail = player_mod_avails
                    .get(mod_name)
                    .and_then(|m| m.get(act_name))
                    .map(ProtectedBddSlot::get)
                    .unwrap_or_else(dd::bdd_zero);
                act_avail_all.set(dd::bdd_and(act_avail_all.get(), mod_avail));
            }
            not_avail.replace(dd::bdd_not(act_avail_all.get()));
            stuck_p.set(dd::bdd_and(stuck_p.get(), not_avail.get()));
        }

        idle_alpha.replace(dd::encode_index_bdd(
            &csg.state.mgr,
            &csg.player_act_var_indices[p],
            0,
        ));
        idle_bdd.replace(dd::bdd_and(stuck_p.get(), idle_alpha.get()));
        idle_bdd.set(dd::bdd_and(idle_bdd.get(), player_ident[p].get()));
        idle_add.replace(dd::bdd_to_add(idle_bdd.get()));
        t_p.replace(dd::add_plus(player_theta[p].get(), idle_add.get()));
        transitions.set(dd::add_times(transitions.get(), t_p.get()));
    }

    csg.set_transitions(transitions.get());
    translate_csg_rewards(csg, all_curr_range.get());
}

/// Builds per-structure state reward ADDs `R^r_state(s)` and transition reward
/// ADDs `R^r_trans(s, a)` for a CSG (filtered to `reachable` and `avail` after BFS).
fn translate_csg_rewards(csg: &mut SymbolicCSG, all_curr_range: BddNode) {
    let reward_structs = csg.ast.rewards.clone();
    if reward_structs.is_empty() {
        return;
    }

    let mut state_rewards = Vec::with_capacity(reward_structs.len());
    let mut trans_rewards = Vec::with_capacity(reward_structs.len());

    protected_add!(state_rew);
    protected_add!(trans_rew);
    protected_add!(raw_guard_add);
    protected_bdd!(raw_guard_bdd);
    protected_bdd!(guard_bdd);
    protected_add!(raw_val);
    protected_add!(val_add);
    protected_bdd!(act_bdd);
    protected_add!(item_add);

    for rew_struct in &reward_structs {
        state_rew.replace(dd::add_zero());
        trans_rew.replace(dd::add_zero());

        for item in &rew_struct.items {
            raw_guard_add.replace(translate_expr_in_state(
                &item.guard,
                &mut csg.state,
                &csg.info,
            ));
            raw_guard_bdd.replace(dd::add_to_bdd(raw_guard_add.get()));
            guard_bdd.replace(dd::bdd_and(raw_guard_bdd.get(), all_curr_range));
            if guard_bdd.get() == dd::bdd_zero() {
                continue;
            }

            raw_val.replace(translate_expr_in_state(
                &item.reward,
                &mut csg.state,
                &csg.info,
            ));
            val_add.replace(dd::add_mask(raw_val.get(), guard_bdd.get()));

            if let Some(actions) = &item.actions {
                act_bdd.replace(encode_csg_action_list(csg, actions));
                item_add.replace(dd::add_mask(val_add.get(), act_bdd.get()));
                trans_rew.set(dd::add_plus(trans_rew.get(), item_add.get()));
            } else {
                state_rew.set(dd::add_plus(state_rew.get(), val_add.get()));
            }
        }

        state_rewards.push(ProtectedAddSlot::new(state_rew.get()));
        trans_rewards.push(ProtectedAddSlot::new(trans_rew.get()));
    }

    csg.set_rewards(state_rewards, trans_rewards);
}

/// Top-level symbolic CSG construction pipeline.
pub fn build_symbolic_csg(ast: CSGAst, model_info: CSGModelInfo) -> SymbolicCSG {
    let mut csg = SymbolicCSG::new(ast, model_info);
    allocate_csg_dd_vars(&mut csg);
    translate_csg(&mut csg);
    info!("Constructed CSG transition ADD");
    compute_reachable_and_filter_csg(&mut csg);
    csg
}
