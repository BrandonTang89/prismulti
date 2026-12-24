//! Compositional symbolic construction of DTMC and MDP decision diagrams.
//!
//! Translates a semantically analyzed [`crate::ast::DTMCAst`] or [`crate::ast::MDPAst`]
//! into a [`crate::symbolic_dtmc::SymbolicDTMC`] or [`crate::symbolic_mdp::SymbolicMDP`],
//! allocating DD variables, building module transition ADDs, composing actions,
//! and running reachability filtering:
//! - [`build_symbolic_dtmc`]: builds 2D transition ADD `P(s, s')` with uniform action normalization.
//! - [`build_symbolic_mdp`]: allocates top-level nondeterministic bits `(A_sel, A_local)` above
//!   interleaved `(S, S')` state bits and builds the 3D transition ADD `T(s, a, s')` without
//!   uniform normalization.

use std::collections::{HashMap, HashSet};

#[allow(unused_imports)]
use tracing::{debug, info, trace};

use crate::analyze::{BasicModelInfo, DTMCModelInfo, MDPModelInfo};
use crate::ast::*;
use crate::dd_manager::AddNode;
use crate::dd_manager::dd;
use crate::dd_manager::protected_slot::ProtectedAddSlot;
use crate::protected_add;
use crate::protected_bdd;
use crate::reachability::{compute_reachable_and_filter, compute_reachable_and_filter_mdp};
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
