//! Semantic analysis and normalization for PRISM DTMC, MDP, and CSG models.
//!
//! Expands formulas and renamed modules, resolves and folds constants
//! (incorporating CLI `--const` overrides), expands `label` definitions into
//! properties, performs type, domain, and player/action ownership validation,
//! and produces deterministic [`BasicModelInfo`] / [`CSGModelInfo`] metadata
//! consumed by symbolic construction and model checking.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Deref;

use crate::ast::*;
use anyhow::{Result, anyhow, bail};

/// Normalized structural metadata collected during semantic analysis.
#[derive(Clone, Debug)]
pub struct BasicModelInfo {
    /// Module names in declaration order (including expanded renamed modules).
    pub module_names: Vec<String>,

    /// Explicit action labels in deterministic first-appearance order.
    pub explicit_actions: Vec<String>,

    /// Explicit action label -> Vec(modules with commands with this label),
    /// in module declaration order. Does not include unlabeled commands.
    pub modules_of_act: HashMap<String, Vec<String>>,

    /// Module name -> count of unlabeled (asynchronous) commands in that module.
    pub async_cmd_counts: HashMap<String, usize>,

    /// Explicit action label -> (module name -> count of commands with that label).
    pub act_cmd_counts: HashMap<String, HashMap<String, usize>>,

    /// LocalVarName -> ModuleName
    pub module_of_var: HashMap<String, String>,

    /// VariableName -> (lo, hi)
    pub var_bounds: HashMap<String, (i32, i32)>,
}

impl BasicModelInfo {
    /// Returns true when an explicit action synchronises two or more modules.
    pub fn is_sync_action(&self, act: &str) -> bool {
        self.modules_of_act
            .get(act)
            .is_some_and(|modules| modules.len() >= 2)
    }

    /// Returns module names (in declaration order) that have at least one unlabeled command.
    pub fn async_modules(&self) -> Vec<&str> {
        self.module_names
            .iter()
            .filter(|m| self.async_cmd_count(m) > 0)
            .map(String::as_str)
            .collect()
    }

    /// Number of unlabeled (asynchronous) commands in `module`.
    pub fn async_cmd_count(&self, module: &str) -> usize {
        self.async_cmd_counts.get(module).copied().unwrap_or(0)
    }

    /// Number of commands with explicit action `act` in `module`.
    pub fn cmd_count_for_action(&self, act: &str, module: &str) -> usize {
        self.act_cmd_counts
            .get(act)
            .and_then(|per_mod| per_mod.get(module))
            .copied()
            .unwrap_or(0)
    }
}

/// Semantic analysis metadata for a DTMC model.
pub type DTMCModelInfo = BasicModelInfo;

/// Semantic analysis metadata for an MDP model.
pub type MDPModelInfo = BasicModelInfo;

/// Semantic analysis metadata for a Concurrent Stochastic Game (CSG) model.
#[derive(Clone, Debug)]
pub struct CSGModelInfo {
    /// Shared module/variable bounds metadata (accessible via `Deref`).
    pub basic: BasicModelInfo,
    /// Player names in declaration order (`0..num_players`).
    pub player_names: Vec<String>,
    /// Modules controlled by each player `p` (in player declaration order).
    pub player_modules: Vec<Vec<String>>,
    /// Module name -> owning player index (`None` for non-player modules).
    pub player_of_module: HashMap<String, usize>,
    /// Non-player module names in declaration order.
    pub non_player_modules: Vec<String>,
    /// Non-idle action names owned by each player `p` in deterministic first-appearance order.
    /// Local action encoding: `0` = idle `⊥_p`, `1 + i` = `player_actions[p][i]`.
    pub player_actions: Vec<Vec<String>>,
    /// Explicit action name -> `(owner_player_idx, 1-based local_action_idx)`.
    pub action_owner_and_idx: HashMap<String, (usize, usize)>,
    /// Reward structure names in declaration order (`None` for unnamed structures).
    pub reward_struct_names: Vec<Option<String>>,
}

impl Deref for CSGModelInfo {
    type Target = BasicModelInfo;

    fn deref(&self) -> &Self::Target {
        &self.basic
    }
}

impl CSGModelInfo {
    /// Number of players declared in the CSG.
    pub fn num_players(&self) -> usize {
        self.player_names.len()
    }

    /// Looks up a 0-based player index by player name.
    pub fn player_index_by_name(&self, name: &str) -> Option<usize> {
        self.player_names.iter().position(|n| n == name)
    }

    /// Returns `true` when `module` is controlled by a player.
    pub fn is_player_module(&self, module: &str) -> bool {
        self.player_of_module.contains_key(module)
    }
}

/// Semantically analyzes and normalizes a parsed DTMC model and its properties in place.
///
/// Applies `const_overrides`, expands formulas and renamed modules, resolves and folds
/// constants and labels, validates types and temporal bounds, and returns [`DTMCModelInfo`].
pub fn analyse_dtmc(
    model: &mut DTMCAst,
    const_overrides: &HashMap<String, String>,
) -> Result<DTMCModelInfo> {
    let (info, symbol_types, constant_values, labels_by_name, formulas_by_name) =
        analyse_common_model(&mut model.basic, const_overrides, false)?;

    analyze_properties(
        &mut model.properties,
        &symbol_types,
        &constant_values,
        &labels_by_name,
        &formulas_by_name,
    )?;

    Ok(info)
}

/// Semantically analyzes and normalizes a parsed MDP model and its properties in place.
///
/// Applies `const_overrides`, expands formulas and renamed modules (including explicit action
/// renames while keeping unlabeled `[]` commands unlabeled), resolves and folds
/// constants and labels, validates types and temporal bounds, and returns [`MDPModelInfo`].
pub fn analyse_mdp(
    model: &mut MDPAst,
    const_overrides: &HashMap<String, String>,
) -> Result<MDPModelInfo> {
    let (info, symbol_types, constant_values, labels_by_name, formulas_by_name) =
        analyse_common_model(&mut model.basic, const_overrides, false)?;

    analyze_properties(
        &mut model.properties,
        &symbol_types,
        &constant_values,
        &labels_by_name,
        &formulas_by_name,
    )?;

    Ok(info)
}

/// Semantically analyzes and normalizes a parsed CSG model and its properties in place.
///
/// Applies `const_overrides`, expands formulas before renamed modules, resolves and folds
/// constants and labels, validates player/module ownership, disjoint per-player actions,
/// distinct-player multi-action lists, primed update RHS expressions, and coalition queries.
pub fn analyse_csg(
    model: &mut CSGAst,
    const_overrides: &HashMap<String, String>,
) -> Result<CSGModelInfo> {
    let (basic, symbol_types, constant_values, labels_by_name, formulas_by_name) =
        analyse_common_model(&mut model.basic, const_overrides, true)?;

    if model.model.players.is_empty() {
        bail!("CSG model must declare at least one player");
    }

    let module_name_set: HashSet<&str> = basic.module_names.iter().map(String::as_str).collect();
    let mut player_names = Vec::with_capacity(model.model.players.len());
    let mut player_name_set: HashSet<String> = HashSet::new();
    let mut player_modules: Vec<Vec<String>> = Vec::with_capacity(model.model.players.len());
    let mut player_of_module: HashMap<String, usize> = HashMap::new();

    for (p_idx, player) in model.model.players.iter().enumerate() {
        if !player_name_set.insert(player.name.clone()) {
            bail!("Duplicate player declaration '{}'.", player.name);
        }
        if player.modules.is_empty() {
            bail!("Player '{}' must control at least one module.", player.name);
        }
        let mut owned = Vec::with_capacity(player.modules.len());
        for mod_name in &player.modules {
            if !module_name_set.contains(mod_name.as_str()) {
                bail!(
                    "Player '{}' references unknown module '{}'.",
                    player.name,
                    mod_name
                );
            }
            if let Some(&prev_player) = player_of_module.get(mod_name) {
                bail!(
                    "Module '{}' is assigned to multiple players ('{}' and '{}').",
                    mod_name,
                    model.model.players[prev_player].name,
                    player.name
                );
            }
            player_of_module.insert(mod_name.clone(), p_idx);
            owned.push(mod_name.clone());
        }
        player_names.push(player.name.clone());
        player_modules.push(owned);
    }

    let non_player_modules: Vec<String> = basic
        .module_names
        .iter()
        .filter(|m| !player_of_module.contains_key(m.as_str()))
        .cloned()
        .collect();

    // Pass 1: Collect primary action ownership from player-controlled modules.
    let mut player_actions: Vec<Vec<String>> = vec![Vec::new(); player_names.len()];
    let mut action_owner_and_idx: HashMap<String, (usize, usize)> = HashMap::new();

    for module in &model.basic.modules {
        let Some(&owner) = player_of_module.get(&module.name) else {
            continue;
        };
        for command in &module.commands {
            let Some(primary_action) = command.labels.first() else {
                bail!(
                    "Commands in player-controlled module '{}' (player '{}') cannot be unlabelled.",
                    module.name,
                    player_names[owner]
                );
            };
            if let Some(&(existing_owner, _)) = action_owner_and_idx.get(primary_action) {
                if existing_owner != owner {
                    bail!(
                        "Action '{}' in module '{}' (player '{}') is already owned by player '{}'. Player action sets must be disjoint.",
                        primary_action,
                        module.name,
                        player_names[owner],
                        player_names[existing_owner]
                    );
                }
            } else {
                player_actions[owner].push(primary_action.clone());
                let local_idx = player_actions[owner].len(); // 1-based; 0 is reserved for idle
                action_owner_and_idx.insert(primary_action.clone(), (owner, local_idx));
            }
        }
    }

    // Pass 2: Validate every action list in every module (player and non-player).
    for module in &model.basic.modules {
        for command in &module.commands {
            let mut seen_players: HashSet<usize> = HashSet::new();
            for action in &command.labels {
                let Some(&(owner, _)) = action_owner_and_idx.get(action) else {
                    bail!(
                        "Action '{}' in module '{}' is not owned by any player module.",
                        action,
                        module.name
                    );
                };
                if !seen_players.insert(owner) {
                    bail!(
                        "Command in module '{}' has multiple actions belonging to player '{}': {:?}",
                        module.name,
                        player_names[owner],
                        command.labels
                    );
                }
            }
        }
    }

    // Pass 2b: Validate and normalize CSG reward structures.
    let mut reward_struct_names: Vec<Option<String>> =
        Vec::with_capacity(model.basic.rewards.len());
    let mut seen_reward_names: HashSet<String> = HashSet::new();
    for (rew_idx, rew_struct) in model.basic.rewards.iter_mut().enumerate() {
        let rew_label = match &rew_struct.name {
            Some(name) => {
                if !seen_reward_names.insert(name.clone()) {
                    bail!("Duplicate reward structure declaration '\"{}\"'.", name);
                }
                format!("\"{}\"", name)
            }
            None => format!("#{}", rew_idx + 1),
        };
        reward_struct_names.push(rew_struct.name.clone());

        for item in &mut rew_struct.items {
            if let Some(actions) = &item.actions {
                let mut seen_players: HashSet<usize> = HashSet::new();
                for action in actions {
                    let Some(&(owner, _)) = action_owner_and_idx.get(action) else {
                        bail!(
                            "Action '{}' in reward structure {} is not owned by any player module.",
                            action,
                            rew_label
                        );
                    };
                    if !seen_players.insert(owner) {
                        bail!(
                            "Reward item in structure {} has multiple actions belonging to player '{}': {:?}",
                            rew_label,
                            player_names[owner],
                            actions
                        );
                    }
                }
            }

            expand_label_refs_in_box_expr(&mut item.guard, &labels_by_name)?;
            expand_label_refs_in_box_expr(&mut item.reward, &labels_by_name)?;
            ensure_no_primed_idents(
                &item.guard,
                &format!("In guard of reward structure {}", rew_label),
            )?;
            ensure_no_primed_idents(
                &item.reward,
                &format!("In reward expression of reward structure {}", rew_label),
            )?;
            fold_box_expr(&mut item.guard, &constant_values);
            fold_box_expr(&mut item.reward, &constant_values);

            type_check_expr(&item.guard, &symbol_types)
                .map_err(|e| anyhow!("In guard of reward structure {}: {}", rew_label, e))?;
            ensure_type_ok(
                infer_expr_type(&item.guard, &symbol_types)? == TypeKind::Bool,
                format!(
                    "Guard in reward structure {} must have type bool",
                    rew_label
                ),
            )?;

            type_check_expr(&item.reward, &symbol_types)
                .map_err(|e| anyhow!("In expression of reward structure {}: {}", rew_label, e))?;
            let rew_ty = infer_expr_type(&item.reward, &symbol_types)?;
            ensure_type_ok(
                rew_ty == TypeKind::Int || rew_ty == TypeKind::Float,
                format!(
                    "Reward expression in structure {} must be int or float, found {}",
                    rew_label,
                    rew_ty.as_str()
                ),
            )?;
        }
    }

    let info = CSGModelInfo {
        basic,
        player_names,
        player_modules,
        player_of_module,
        non_player_modules,
        player_actions,
        action_owner_and_idx,
        reward_struct_names,
    };

    // Pass 3: Resolve coalitions, reward structures, and analyze CSG properties.
    for property in &mut model.properties {
        match property {
            CSGProperty::MaxProbQuery { coalition, path }
            | CSGProperty::MinProbQuery { coalition, path } => {
                *coalition = resolve_coalition(coalition, &info)?;
                expand_formulas_in_path_formula(path, &formulas_by_name)?;
                expand_label_refs_in_path_formula(path, &labels_by_name)?;
                fold_path_formula(path, &constant_values);
                type_check_path_formula(path, &symbol_types)?;
                validate_path_formula_semantics(path, &symbol_types)?;
            }
            CSGProperty::MaxRewardQuery {
                coalition,
                reward_struct,
                formula,
            }
            | CSGProperty::MinRewardQuery {
                coalition,
                reward_struct,
                formula,
            } => {
                *coalition = resolve_coalition(coalition, &info)?;
                *reward_struct = resolve_reward_struct(reward_struct, &info)?;
                analyze_csg_reward_formula(
                    formula,
                    &symbol_types,
                    &constant_values,
                    &labels_by_name,
                    &formulas_by_name,
                )?;
            }
            CSGProperty::NonZeroSumQuery(_) => {}
        }
    }

    Ok(info)
}

fn resolve_reward_struct(
    rew_ref: &RewardStructRef,
    info: &CSGModelInfo,
) -> Result<RewardStructRef> {
    let count = info.reward_struct_names.len();
    match rew_ref {
        RewardStructRef::Default => {
            if count == 0 {
                bail!(
                    "Reward property references default reward structure, but model defines none."
                );
            }
            Ok(RewardStructRef::Resolved(0))
        }
        RewardStructRef::Name(name) => {
            let Some(idx) = info
                .reward_struct_names
                .iter()
                .position(|n| n.as_deref() == Some(name.as_str()))
            else {
                bail!("Unknown reward structure '\"{}\"'.", name);
            };
            Ok(RewardStructRef::Resolved(idx))
        }
        RewardStructRef::Index(one_based) => {
            if *one_based == 0 || *one_based > count {
                bail!(
                    "Reward structure index {} out of range 1..={} (model defines {} reward structure(s)).",
                    one_based,
                    count,
                    count
                );
            }
            Ok(RewardStructRef::Resolved(one_based - 1))
        }
        RewardStructRef::Resolved(idx) => {
            if *idx >= count {
                bail!(
                    "Resolved reward structure index {} out of bounds (model has {} reward structures).",
                    idx,
                    count
                );
            }
            Ok(RewardStructRef::Resolved(*idx))
        }
    }
}

fn analyze_csg_reward_formula(
    formula: &mut RewardFormula,
    symbol_types: &HashMap<String, TypeKind>,
    constant_values: &HashMap<String, Expr>,
    labels_by_name: &HashMap<String, Box<Expr>>,
    formulas_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    let is_inst = matches!(formula, RewardFormula::Instantaneous(_));
    match formula {
        RewardFormula::Instantaneous(k) | RewardFormula::BoundedCumulative(k) => {
            let kind = if is_inst {
                "Instantaneous reward (I=k)"
            } else {
                "Bounded cumulative reward (C<=k)"
            };
            expand_formulas_in_box_expr(k, formulas_by_name)?;
            expand_label_refs_in_box_expr(k, labels_by_name)?;
            ensure_no_primed_idents(k, &format!("In {kind} bound"))?;
            fold_box_expr(k, constant_values);
            type_check_expr(k, symbol_types).map_err(|e| anyhow!("In {kind} bound: {}", e))?;
            ensure_type_ok(
                infer_expr_type(k, symbol_types)? == TypeKind::Int,
                format!("{kind} bound must have type int"),
            )?;
            match k.as_ref() {
                Expr::IntLit(v) if *v >= 0 => Ok(()),
                Expr::IntLit(v) => bail!("{kind} bound must be non-negative, found {v}"),
                _ => bail!("{kind} bound must fold to a non-negative integer literal"),
            }
        }
        RewardFormula::Reachability(phi) => {
            expand_formulas_in_box_expr(phi, formulas_by_name)?;
            expand_label_refs_in_box_expr(phi, labels_by_name)?;
            ensure_no_primed_idents(phi, "In reachability reward target")?;
            fold_box_expr(phi, constant_values);
            type_check_expr(phi, symbol_types)
                .map_err(|e| anyhow!("In reachability reward target: {}", e))?;
            ensure_type_ok(
                infer_expr_type(phi, symbol_types)? == TypeKind::Bool,
                "Reachability reward target (F phi) must have type bool",
            )
        }
        RewardFormula::TotalCumulative => Ok(()),
    }
}

fn resolve_coalition(coalition: &Coalition, info: &CSGModelInfo) -> Result<Coalition> {
    match coalition {
        Coalition::All => Ok(Coalition::Resolved((0..info.num_players()).collect())),
        Coalition::Resolved(indices) => {
            for &idx in indices {
                if idx >= info.num_players() {
                    bail!(
                        "Resolved coalition player index {} out of bounds (model has {} players).",
                        idx,
                        info.num_players()
                    );
                }
            }
            Ok(Coalition::Resolved(indices.clone()))
        }
        Coalition::Players(refs) => {
            let mut resolved = BTreeSet::new();
            for pref in refs {
                match pref {
                    PlayerRef::Name(name) => {
                        let Some(idx) = info.player_index_by_name(name) else {
                            bail!("Unknown player '{}' in coalition.", name);
                        };
                        resolved.insert(idx);
                    }
                    PlayerRef::Index(one_based) => {
                        if *one_based == 0 || *one_based > info.num_players() {
                            bail!(
                                "Player index {} in coalition out of range 1..={}.",
                                one_based,
                                info.num_players()
                            );
                        }
                        resolved.insert(one_based - 1);
                    }
                }
            }
            Ok(Coalition::Resolved(resolved.into_iter().collect()))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypeKind {
    Bool,
    Int,
    Float,
}

impl TypeKind {
    fn as_str(self) -> &'static str {
        match self {
            TypeKind::Bool => "bool",
            TypeKind::Int => "int",
            TypeKind::Float => "float",
        }
    }
}

fn const_type_to_kind(const_type: &ConstType) -> TypeKind {
    match const_type {
        ConstType::Bool => TypeKind::Bool,
        ConstType::Int => TypeKind::Int,
        ConstType::Float => TypeKind::Float,
    }
}

fn var_type_to_kind(var_type: &VarType) -> TypeKind {
    match var_type {
        VarType::Bool => TypeKind::Bool,
        VarType::BoundedInt { .. } => TypeKind::Int,
    }
}

fn const_cli_value_expr(value: &str, expected: TypeKind, name: &str) -> Result<Box<Expr>> {
    match expected {
        TypeKind::Bool => match value {
            "true" => Ok(Box::new(Expr::BoolLit(true))),
            "false" => Ok(Box::new(Expr::BoolLit(false))),
            _ => bail!(
                "Invalid bool constant override for '{}': '{}'. Expected 'true' or 'false'.",
                name,
                value
            ),
        },
        TypeKind::Int => {
            let parsed = value.parse::<i32>().map_err(|_| {
                anyhow!("Invalid int constant override for '{}': '{}'.", name, value)
            })?;
            Ok(Box::new(Expr::IntLit(parsed)))
        }
        TypeKind::Float => {
            let parsed = value.parse::<f64>().map_err(|_| {
                anyhow!(
                    "Invalid float constant override for '{}': '{}'.",
                    name,
                    value
                )
            })?;
            Ok(Box::new(Expr::FloatLit(parsed)))
        }
    }
}

fn infer_expr_type(expr: &Expr, symbol_types: &HashMap<String, TypeKind>) -> Result<TypeKind> {
    let err = |msg: String| anyhow!(msg);
    match expr {
        Expr::BoolLit(_) => Ok(TypeKind::Bool),
        Expr::IntLit(_) => Ok(TypeKind::Int),
        Expr::FloatLit(_) => Ok(TypeKind::Float),
        Expr::LabelRef(name) => Err(err(format!("Unresolved label reference '\"{}\"'.", name))),
        Expr::Ident(name) | Expr::PrimedIdent(name) => symbol_types
            .get(name)
            .copied()
            .ok_or_else(|| err(format!("Unknown identifier '{}'.", name))),
        Expr::UnaryOp { op, operand } => {
            let t = infer_expr_type(operand, symbol_types)?;
            match op {
                UnOp::Not => {
                    if t == TypeKind::Bool {
                        Ok(TypeKind::Bool)
                    } else {
                        Err(err(format!(
                            "Type error: operator '!' expects bool but found {}.",
                            t.as_str()
                        )))
                    }
                }
                UnOp::Neg => {
                    if t == TypeKind::Int || t == TypeKind::Float {
                        Ok(t)
                    } else {
                        Err(err(format!(
                            "Type error: unary '-' expects int/float but found {}.",
                            t.as_str()
                        )))
                    }
                }
            }
        }
        Expr::BinOp { lhs, op, rhs } => {
            let lt = infer_expr_type(lhs, symbol_types)?;
            let rt = infer_expr_type(rhs, symbol_types)?;
            match op {
                BinOp::And | BinOp::Or => {
                    if lt == TypeKind::Bool && rt == TypeKind::Bool {
                        Ok(TypeKind::Bool)
                    } else {
                        Err(err(format!(
                            "Type error: logical operator expects bool/bool but found {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )))
                    }
                }
                BinOp::Plus | BinOp::Minus | BinOp::Mul | BinOp::Div => {
                    let numeric = |t: TypeKind| t == TypeKind::Int || t == TypeKind::Float;
                    if !numeric(lt) || !numeric(rt) {
                        return Err(err(format!(
                            "Type error: arithmetic operator expects numeric operands but found {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )));
                    }
                    let produces_float =
                        matches!(op, BinOp::Div) || lt == TypeKind::Float || rt == TypeKind::Float;
                    if produces_float {
                        Ok(TypeKind::Float)
                    } else {
                        Ok(TypeKind::Int)
                    }
                }
                BinOp::Lt | BinOp::Leq | BinOp::Gt | BinOp::Geq => {
                    let numeric = |t: TypeKind| t == TypeKind::Int || t == TypeKind::Float;
                    if numeric(lt) && numeric(rt) {
                        Ok(TypeKind::Bool)
                    } else {
                        Err(err(format!(
                            "Type error: comparison expects numeric operands but found {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )))
                    }
                }
                BinOp::Eq | BinOp::Neq => {
                    if lt == rt
                        || ((lt == TypeKind::Int || lt == TypeKind::Float)
                            && (rt == TypeKind::Int || rt == TypeKind::Float))
                    {
                        Ok(TypeKind::Bool)
                    } else {
                        Err(err(format!(
                            "Type error: equality compares incompatible types {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )))
                    }
                }
            }
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            let ct = infer_expr_type(cond, symbol_types)?;
            if ct != TypeKind::Bool {
                return Err(err(format!(
                    "Type error: ternary condition must be bool, found {}.",
                    ct.as_str()
                )));
            }
            let tt = infer_expr_type(then_branch, symbol_types)?;
            let et = infer_expr_type(else_branch, symbol_types)?;
            if tt == et {
                Ok(tt)
            } else if (tt == TypeKind::Int || tt == TypeKind::Float)
                && (et == TypeKind::Int || et == TypeKind::Float)
            {
                Ok(TypeKind::Float)
            } else {
                Err(err(format!(
                    "Type error: ternary branches have incompatible types {}/{}.",
                    tt.as_str(),
                    et.as_str()
                )))
            }
        }
        Expr::FuncCall { func, args } => {
            let numeric = |t: TypeKind| t == TypeKind::Int || t == TypeKind::Float;
            match func {
                BuiltinFunc::Min | BuiltinFunc::Max => {
                    if args.len() < 2 {
                        return Err(err(format!(
                            "Function '{}' expects at least 2 arguments, found {}.",
                            func,
                            args.len()
                        )));
                    }
                    let mut has_float = false;
                    for arg in args {
                        let at = infer_expr_type(arg, symbol_types)?;
                        if !numeric(at) {
                            return Err(err(format!(
                                "Type error: '{}' expects numeric arguments, found {}.",
                                func,
                                at.as_str()
                            )));
                        }
                        if at == TypeKind::Float {
                            has_float = true;
                        }
                    }
                    Ok(if has_float {
                        TypeKind::Float
                    } else {
                        TypeKind::Int
                    })
                }
                BuiltinFunc::Pow => {
                    if args.len() != 2 {
                        return Err(err(format!(
                            "Function 'pow' expects 2 arguments, found {}.",
                            args.len()
                        )));
                    }
                    let lt = infer_expr_type(&args[0], symbol_types)?;
                    let rt = infer_expr_type(&args[1], symbol_types)?;
                    if !numeric(lt) || !numeric(rt) {
                        return Err(err(format!(
                            "Type error: 'pow' expects numeric operands, found {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )));
                    }
                    let neg_int_exp = matches!(args[1].as_ref(), Expr::IntLit(v) if *v < 0)
                        || matches!(args[1].as_ref(), Expr::UnaryOp { op: UnOp::Neg, .. });
                    if lt == TypeKind::Int && rt == TypeKind::Int && !neg_int_exp {
                        Ok(TypeKind::Int)
                    } else {
                        Ok(TypeKind::Float)
                    }
                }
                BuiltinFunc::Floor => {
                    if args.len() != 1 {
                        return Err(err(format!(
                            "Function 'floor' expects 1 argument, found {}.",
                            args.len()
                        )));
                    }
                    let at = infer_expr_type(&args[0], symbol_types)?;
                    if !numeric(at) {
                        return Err(err(format!(
                            "Type error: 'floor' expects a numeric argument, found {}.",
                            at.as_str()
                        )));
                    }
                    Ok(TypeKind::Int)
                }
                BuiltinFunc::Mod => {
                    if args.len() != 2 {
                        return Err(err(format!(
                            "Function 'mod' expects 2 arguments, found {}.",
                            args.len()
                        )));
                    }
                    let lt = infer_expr_type(&args[0], symbol_types)?;
                    let rt = infer_expr_type(&args[1], symbol_types)?;
                    if lt != TypeKind::Int || rt != TypeKind::Int {
                        return Err(err(format!(
                            "Type error: 'mod' expects int/int arguments, found {}/{}.",
                            lt.as_str(),
                            rt.as_str()
                        )));
                    }
                    Ok(TypeKind::Int)
                }
            }
        }
    }
}

fn ensure_type_ok(ok: bool, message: impl Into<String>) -> Result<()> {
    if ok { Ok(()) } else { bail!(message.into()) }
}

fn expr_to_f64(expr: &Expr) -> f64 {
    match expr {
        Expr::IntLit(v) => *v as f64,
        Expr::FloatLit(v) => *v,
        Expr::BoolLit(v) => {
            if *v {
                1.0
            } else {
                0.0
            }
        }
        _ => panic!("Expected folded literal expression"),
    }
}

fn fold_expr(expr: &Expr, constant_values: &HashMap<String, Expr>) -> Expr {
    match expr {
        Expr::BoolLit(v) => Expr::BoolLit(*v),
        Expr::IntLit(v) => Expr::IntLit(*v),
        Expr::FloatLit(v) => Expr::FloatLit(*v),
        Expr::LabelRef(name) => Expr::LabelRef(name.clone()),
        Expr::Ident(name) => constant_values
            .get(name)
            .cloned()
            .unwrap_or_else(|| Expr::Ident(name.clone())),
        Expr::PrimedIdent(name) => Expr::PrimedIdent(name.clone()),
        Expr::UnaryOp { op, operand } => {
            let operand = fold_expr(operand, constant_values);
            match (op, operand) {
                (UnOp::Not, Expr::BoolLit(v)) => Expr::BoolLit(!v),
                (UnOp::Neg, Expr::IntLit(v)) => Expr::IntLit(-v),
                (UnOp::Neg, Expr::FloatLit(v)) => Expr::FloatLit(-v),
                (UnOp::Not, other) => Expr::UnaryOp {
                    op: UnOp::Not,
                    operand: Box::new(other),
                },
                (UnOp::Neg, other) => Expr::UnaryOp {
                    op: UnOp::Neg,
                    operand: Box::new(other),
                },
            }
        }
        Expr::BinOp { lhs, op, rhs } => {
            let lhs = fold_expr(lhs, constant_values);
            let rhs = fold_expr(rhs, constant_values);
            match (&lhs, op, &rhs) {
                (Expr::IntLit(a), BinOp::Plus, Expr::IntLit(b)) => Expr::IntLit(a + b),
                (Expr::IntLit(a), BinOp::Minus, Expr::IntLit(b)) => Expr::IntLit(a - b),
                (Expr::IntLit(a), BinOp::Mul, Expr::IntLit(b)) => Expr::IntLit(a * b),
                (Expr::IntLit(a), BinOp::Div, Expr::IntLit(b)) => {
                    Expr::FloatLit(*a as f64 / *b as f64)
                }
                (Expr::BoolLit(a), BinOp::And, Expr::BoolLit(b)) => Expr::BoolLit(*a && *b),
                (Expr::BoolLit(a), BinOp::Or, Expr::BoolLit(b)) => Expr::BoolLit(*a || *b),
                (Expr::BoolLit(a), BinOp::Eq, Expr::BoolLit(b)) => Expr::BoolLit(a == b),
                (Expr::BoolLit(a), BinOp::Neq, Expr::BoolLit(b)) => Expr::BoolLit(a != b),
                (Expr::IntLit(_) | Expr::FloatLit(_), _, Expr::IntLit(_) | Expr::FloatLit(_)) => {
                    let a = expr_to_f64(&lhs);
                    let b = expr_to_f64(&rhs);
                    match op {
                        BinOp::Plus => Expr::FloatLit(a + b),
                        BinOp::Minus => Expr::FloatLit(a - b),
                        BinOp::Mul => Expr::FloatLit(a * b),
                        BinOp::Div => Expr::FloatLit(a / b),
                        BinOp::Lt => Expr::BoolLit(a < b),
                        BinOp::Leq => Expr::BoolLit(a <= b),
                        BinOp::Gt => Expr::BoolLit(a > b),
                        BinOp::Geq => Expr::BoolLit(a >= b),
                        BinOp::Eq => Expr::BoolLit((a - b).abs() < 1e-12),
                        BinOp::Neq => Expr::BoolLit((a - b).abs() >= 1e-12),
                        _ => Expr::BinOp {
                            lhs: Box::new(lhs),
                            op: op.clone(),
                            rhs: Box::new(rhs),
                        },
                    }
                }
                _ => Expr::BinOp {
                    lhs: Box::new(lhs),
                    op: op.clone(),
                    rhs: Box::new(rhs),
                },
            }
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            let cond = fold_expr(cond, constant_values);
            let then_branch = fold_expr(then_branch, constant_values);
            let else_branch = fold_expr(else_branch, constant_values);
            match cond {
                Expr::BoolLit(true) => then_branch,
                Expr::BoolLit(false) => else_branch,
                c => Expr::Ternary {
                    cond: Box::new(c),
                    then_branch: Box::new(then_branch),
                    else_branch: Box::new(else_branch),
                },
            }
        }
        Expr::FuncCall { func, args } => {
            let folded_args: Vec<Box<Expr>> = args
                .iter()
                .map(|a| Box::new(fold_expr(a, constant_values)))
                .collect();
            let all_numeric_lits = folded_args
                .iter()
                .all(|a| matches!(a.as_ref(), Expr::IntLit(_) | Expr::FloatLit(_)));
            if !all_numeric_lits {
                return Expr::FuncCall {
                    func: *func,
                    args: folded_args,
                };
            }
            let all_ints = folded_args
                .iter()
                .all(|a| matches!(a.as_ref(), Expr::IntLit(_)));
            match func {
                BuiltinFunc::Min => {
                    if all_ints {
                        let min_v = folded_args
                            .iter()
                            .map(|a| match a.as_ref() {
                                Expr::IntLit(v) => *v,
                                _ => unreachable!(),
                            })
                            .min()
                            .expect("min requires >= 2 args");
                        Expr::IntLit(min_v)
                    } else {
                        let min_v = folded_args
                            .iter()
                            .map(|a| expr_to_f64(a))
                            .fold(f64::INFINITY, f64::min);
                        Expr::FloatLit(min_v)
                    }
                }
                BuiltinFunc::Max => {
                    if all_ints {
                        let max_v = folded_args
                            .iter()
                            .map(|a| match a.as_ref() {
                                Expr::IntLit(v) => *v,
                                _ => unreachable!(),
                            })
                            .max()
                            .expect("max requires >= 2 args");
                        Expr::IntLit(max_v)
                    } else {
                        let max_v = folded_args
                            .iter()
                            .map(|a| expr_to_f64(a))
                            .fold(f64::NEG_INFINITY, f64::max);
                        Expr::FloatLit(max_v)
                    }
                }
                BuiltinFunc::Pow if folded_args.len() == 2 => {
                    match (folded_args[0].as_ref(), folded_args[1].as_ref()) {
                        (Expr::IntLit(a), Expr::IntLit(b)) if *b >= 0 => {
                            if let Some(p) = a.checked_pow(*b as u32) {
                                Expr::IntLit(p)
                            } else {
                                Expr::FloatLit((*a as f64).powf(*b as f64))
                            }
                        }
                        _ => Expr::FloatLit(
                            expr_to_f64(&folded_args[0]).powf(expr_to_f64(&folded_args[1])),
                        ),
                    }
                }
                BuiltinFunc::Floor if folded_args.len() == 1 => match folded_args[0].as_ref() {
                    Expr::IntLit(v) => Expr::IntLit(*v),
                    Expr::FloatLit(v) => Expr::IntLit(v.floor() as i32),
                    _ => unreachable!(),
                },
                BuiltinFunc::Mod if folded_args.len() == 2 => {
                    match (folded_args[0].as_ref(), folded_args[1].as_ref()) {
                        (Expr::IntLit(a), Expr::IntLit(b)) if *b != 0 => {
                            Expr::IntLit(a.rem_euclid(*b))
                        }
                        _ => Expr::FuncCall {
                            func: *func,
                            args: folded_args,
                        },
                    }
                }
                _ => Expr::FuncCall {
                    func: *func,
                    args: folded_args,
                },
            }
        }
    }
}

fn fold_box_expr(expr: &mut Box<Expr>, constant_values: &HashMap<String, Expr>) {
    **expr = fold_expr(expr.as_ref(), constant_values);
}

fn fold_path_formula(path: &mut PathFormula, constant_values: &HashMap<String, Expr>) {
    match path {
        PathFormula::Next(phi) => fold_box_expr(phi, constant_values),
        PathFormula::Until { lhs, rhs, bound } | PathFormula::Release { lhs, rhs, bound } => {
            fold_box_expr(lhs, constant_values);
            fold_box_expr(rhs, constant_values);
            if let Some(k) = bound {
                fold_box_expr(k, constant_values);
            }
        }
    }
}

fn expand_label_refs_in_expr(
    expr: &mut Expr,
    labels_by_name: &HashMap<String, Box<Expr>>,
    resolving: &mut Vec<String>,
) -> Result<()> {
    match expr {
        Expr::LabelRef(name) => {
            if resolving.iter().any(|n| n == name) {
                let mut cycle = resolving.clone();
                cycle.push(name.clone());
                bail!("Cyclic label definition detected: {}", cycle.join(" -> "));
            }

            let label_expr = labels_by_name
                .get(name)
                .cloned()
                .ok_or_else(|| anyhow!("Unknown label reference '\"{}\"'.", name))?;
            resolving.push(name.clone());
            let mut expanded = *label_expr;
            expand_label_refs_in_expr(&mut expanded, labels_by_name, resolving)?;
            resolving.pop();
            *expr = expanded;
            Ok(())
        }
        Expr::UnaryOp { operand, .. } => {
            expand_label_refs_in_expr(operand.as_mut(), labels_by_name, resolving)
        }
        Expr::BinOp { lhs, rhs, .. } => {
            expand_label_refs_in_expr(lhs.as_mut(), labels_by_name, resolving)?;
            expand_label_refs_in_expr(rhs.as_mut(), labels_by_name, resolving)
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            expand_label_refs_in_expr(cond.as_mut(), labels_by_name, resolving)?;
            expand_label_refs_in_expr(then_branch.as_mut(), labels_by_name, resolving)?;
            expand_label_refs_in_expr(else_branch.as_mut(), labels_by_name, resolving)
        }
        Expr::FuncCall { args, .. } => {
            for arg in args {
                expand_label_refs_in_expr(arg.as_mut(), labels_by_name, resolving)?;
            }
            Ok(())
        }
        Expr::BoolLit(_)
        | Expr::IntLit(_)
        | Expr::FloatLit(_)
        | Expr::Ident(_)
        | Expr::PrimedIdent(_) => Ok(()),
    }
}

fn expand_formulas_in_expr(
    expr: &mut Expr,
    formulas_by_name: &HashMap<String, Box<Expr>>,
    resolving: &mut Vec<String>,
) -> Result<()> {
    match expr {
        Expr::Ident(name) => {
            if let Some(formula_expr) = formulas_by_name.get(name).cloned() {
                if resolving.iter().any(|n| n == name) {
                    let mut cycle = resolving.clone();
                    cycle.push(name.clone());
                    bail!("Cyclic formula definition detected: {}", cycle.join(" -> "));
                }
                resolving.push(name.clone());
                let mut expanded = *formula_expr;
                expand_formulas_in_expr(&mut expanded, formulas_by_name, resolving)?;
                resolving.pop();
                *expr = expanded;
            }
            Ok(())
        }
        Expr::PrimedIdent(name) => {
            if formulas_by_name.contains_key(name) {
                bail!(
                    "Formula '{}' cannot be referenced as a primed variable.",
                    name
                );
            }
            Ok(())
        }
        Expr::UnaryOp { operand, .. } => {
            expand_formulas_in_expr(operand.as_mut(), formulas_by_name, resolving)
        }
        Expr::BinOp { lhs, rhs, .. } => {
            expand_formulas_in_expr(lhs.as_mut(), formulas_by_name, resolving)?;
            expand_formulas_in_expr(rhs.as_mut(), formulas_by_name, resolving)
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            expand_formulas_in_expr(cond.as_mut(), formulas_by_name, resolving)?;
            expand_formulas_in_expr(then_branch.as_mut(), formulas_by_name, resolving)?;
            expand_formulas_in_expr(else_branch.as_mut(), formulas_by_name, resolving)
        }
        Expr::FuncCall { args, .. } => {
            for arg in args {
                expand_formulas_in_expr(arg.as_mut(), formulas_by_name, resolving)?;
            }
            Ok(())
        }
        Expr::BoolLit(_) | Expr::IntLit(_) | Expr::FloatLit(_) | Expr::LabelRef(_) => Ok(()),
    }
}

fn expand_formulas_in_box_expr(
    expr: &mut Box<Expr>,
    formulas_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    if formulas_by_name.is_empty() {
        return Ok(());
    }
    expand_formulas_in_expr(expr.as_mut(), formulas_by_name, &mut Vec::new())
}

fn expand_formulas_in_path_formula(
    path: &mut PathFormula,
    formulas_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    if formulas_by_name.is_empty() {
        return Ok(());
    }
    match path {
        PathFormula::Next(phi) => expand_formulas_in_box_expr(phi, formulas_by_name),
        PathFormula::Until { lhs, rhs, bound } | PathFormula::Release { lhs, rhs, bound } => {
            expand_formulas_in_box_expr(lhs, formulas_by_name)?;
            expand_formulas_in_box_expr(rhs, formulas_by_name)?;
            if let Some(k) = bound {
                expand_formulas_in_box_expr(k, formulas_by_name)?;
            }
            Ok(())
        }
    }
}

fn build_and_expand_model_formulas(model: &mut BasicAst) -> Result<HashMap<String, Box<Expr>>> {
    let mut formulas_by_name: HashMap<String, Box<Expr>> = HashMap::new();
    for formula in &model.formulas {
        if formulas_by_name
            .insert(formula.name.clone(), formula.expr.clone())
            .is_some()
        {
            bail!("Duplicate formula declaration '{}'.", formula.name);
        }
    }
    if formulas_by_name.is_empty() {
        return Ok(formulas_by_name);
    }

    // Detect cycles across all declared formulas upfront.
    for name in formulas_by_name.keys() {
        let mut expr = *formulas_by_name[name].clone();
        let mut resolving = vec![name.clone()];
        expand_formulas_in_expr(&mut expr, &formulas_by_name, &mut resolving)?;
    }

    // Reject attempts to rename a formula inside a renamed module declaration.
    for renamed in &model.renamed_modules {
        for (from, _) in &renamed.renames {
            if formulas_by_name.contains_key(from) {
                bail!(
                    "Formula '{}' cannot be renamed in module '{}' (formulas are expanded before module renaming).",
                    from,
                    renamed.name
                );
            }
        }
    }

    // Expand formulas in base modules BEFORE renamed-module expansion.
    for module in &mut model.modules {
        for var_decl in &mut module.local_vars {
            if let VarType::BoundedInt { lo, hi } = &mut var_decl.var_type {
                expand_formulas_in_box_expr(lo, &formulas_by_name)?;
                expand_formulas_in_box_expr(hi, &formulas_by_name)?;
            }
            expand_formulas_in_box_expr(&mut var_decl.init, &formulas_by_name)?;
        }
        for command in &mut module.commands {
            expand_formulas_in_box_expr(&mut command.guard, &formulas_by_name)?;
            for update in &mut command.updates {
                expand_formulas_in_box_expr(&mut update.prob, &formulas_by_name)?;
                for assignment in &mut update.assignments {
                    if let Expr::BinOp {
                        lhs: _,
                        op: BinOp::Eq,
                        rhs,
                    } = assignment.as_mut()
                    {
                        expand_formulas_in_box_expr(rhs, &formulas_by_name)?;
                    } else {
                        expand_formulas_in_box_expr(assignment, &formulas_by_name)?;
                    }
                }
            }
        }
    }

    // Expand formulas in label declarations.
    for label in &mut model.labels {
        expand_formulas_in_box_expr(&mut label.expr, &formulas_by_name)?;
    }

    // Expand formulas in reward structure declarations.
    for rew_struct in &mut model.rewards {
        for item in &mut rew_struct.items {
            expand_formulas_in_box_expr(&mut item.guard, &formulas_by_name)?;
            expand_formulas_in_box_expr(&mut item.reward, &formulas_by_name)?;
        }
    }

    Ok(formulas_by_name)
}

fn expand_label_refs_in_box_expr(
    expr: &mut Box<Expr>,
    labels_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    expand_label_refs_in_expr(expr.as_mut(), labels_by_name, &mut Vec::new())
}

fn expand_label_refs_in_path_formula(
    path: &mut PathFormula,
    labels_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    match path {
        PathFormula::Next(phi) => expand_label_refs_in_box_expr(phi, labels_by_name),
        PathFormula::Until { lhs, rhs, bound } | PathFormula::Release { lhs, rhs, bound } => {
            expand_label_refs_in_box_expr(lhs, labels_by_name)?;
            expand_label_refs_in_box_expr(rhs, labels_by_name)?;
            if let Some(k) = bound {
                expand_label_refs_in_box_expr(k, labels_by_name)?;
            }
            Ok(())
        }
    }
}

fn ensure_no_primed_idents(expr: &Expr, where_msg: &str) -> Result<()> {
    match expr {
        Expr::PrimedIdent(name) => bail!(
            "{}: primed identifier '{}' is not allowed here.",
            where_msg,
            name
        ),
        Expr::UnaryOp { operand, .. } => ensure_no_primed_idents(operand, where_msg),
        Expr::BinOp { lhs, rhs, .. } => {
            ensure_no_primed_idents(lhs, where_msg)?;
            ensure_no_primed_idents(rhs, where_msg)
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            ensure_no_primed_idents(cond, where_msg)?;
            ensure_no_primed_idents(then_branch, where_msg)?;
            ensure_no_primed_idents(else_branch, where_msg)
        }
        Expr::FuncCall { args, .. } => {
            for arg in args {
                ensure_no_primed_idents(arg, where_msg)?;
            }
            Ok(())
        }
        Expr::BoolLit(_)
        | Expr::IntLit(_)
        | Expr::FloatLit(_)
        | Expr::Ident(_)
        | Expr::LabelRef(_) => Ok(()),
    }
}

fn contains_primed_ident(expr: &Expr, target: &str) -> bool {
    match expr {
        Expr::PrimedIdent(name) => name == target,
        Expr::UnaryOp { operand, .. } => contains_primed_ident(operand, target),
        Expr::BinOp { lhs, rhs, .. } => {
            contains_primed_ident(lhs, target) || contains_primed_ident(rhs, target)
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            contains_primed_ident(cond, target)
                || contains_primed_ident(then_branch, target)
                || contains_primed_ident(else_branch, target)
        }
        Expr::FuncCall { args, .. } => args.iter().any(|a| contains_primed_ident(a, target)),
        Expr::BoolLit(_)
        | Expr::IntLit(_)
        | Expr::FloatLit(_)
        | Expr::Ident(_)
        | Expr::LabelRef(_) => false,
    }
}

/// Returns constant names that still have no value expression after applying
/// CLI overrides.
fn missing_constant_values(constants: &[(String, ConstDecl)]) -> Vec<String> {
    constants
        .iter()
        .filter_map(|(name, decl)| decl.value.is_none().then_some(name.clone()))
        .collect()
}

/// Converts a folded constant expression into a resolved literal if it matches
/// the declared constant type (with int-to-float promotion for float constants).
fn fold_resolved_const_value(declared_type: &ConstType, folded: Expr) -> Option<Expr> {
    match (declared_type, folded) {
        (ConstType::Bool, Expr::BoolLit(v)) => Some(Expr::BoolLit(v)),
        (ConstType::Int, Expr::IntLit(v)) => Some(Expr::IntLit(v)),
        (ConstType::Float, Expr::FloatLit(v)) => Some(Expr::FloatLit(v)),
        (ConstType::Float, Expr::IntLit(v)) => Some(Expr::FloatLit(v as f64)),
        _ => None,
    }
}

fn type_check_constant_declarations(
    constants: &[(String, ConstDecl)],
    symbol_types: &HashMap<String, TypeKind>,
) -> Result<()> {
    for (name, decl) in constants {
        let value_expr = decl
            .value
            .as_ref()
            .expect("constant missing value should have been validated before type checking");
        let inferred = infer_expr_type(value_expr, symbol_types)
            .map_err(|e| anyhow!("In constant '{}': {}", name, e))?;
        let declared = const_type_to_kind(&decl.const_type);
        ensure_type_ok(
            inferred == declared || (declared == TypeKind::Float && inferred == TypeKind::Int),
            format!(
                "Type error in constant '{}': declared {} but expression has type {}",
                name,
                declared.as_str(),
                inferred.as_str()
            ),
        )?;
    }
    Ok(())
}

/// Applies CLI constant overrides and resolves each constant declaration to a literal value.
///
/// The resolution process:
/// - first applies `--const` overrides to matching declarations,
/// - requires every constant to have an expression after overrides,
/// - type-checks each declaration against its declared constant type exactly once,
/// - folds expressions using already-resolved constants until all values become literals.
fn apply_and_resolve_constants_for_decls(
    constants: &mut [(String, ConstDecl)],
    symbol_types: &HashMap<String, TypeKind>,
    const_overrides: &HashMap<String, String>,
    context: &str,
) -> Result<HashMap<String, Expr>> {
    let mut resolved_map: HashMap<String, Expr> = HashMap::new();

    for (name, value) in const_overrides {
        let Some(decl) = constants.iter_mut().find(|(n, _)| n == name) else {
            continue;
        };
        let expected = const_type_to_kind(&decl.1.const_type);
        decl.1.value = Some(const_cli_value_expr(value, expected, name)?);
    }

    let missing_values = missing_constant_values(constants);
    if !missing_values.is_empty() {
        bail!(
            "Missing {} constant values: {}",
            context,
            missing_values.join(", ")
        );
    }
    type_check_constant_declarations(constants, symbol_types)?;

    loop {
        let mut changed = false;
        for (name, decl) in constants.iter_mut() {
            if resolved_map.contains_key(name) {
                continue;
            }
            let value_expr = decl
                .value
                .as_mut()
                .expect("constants missing values are validated before resolution");

            let folded = fold_expr(value_expr, &resolved_map);
            if let Some(resolved_value) = fold_resolved_const_value(&decl.const_type, folded) {
                **value_expr = resolved_value.clone();
                resolved_map.insert(name.clone(), resolved_value);
                changed = true;
            }
        }

        if resolved_map.len() == constants.len() {
            break;
        }
        if !changed {
            let unresolved = constants
                .iter()
                .filter_map(|(name, _)| (!resolved_map.contains_key(name)).then_some(name.clone()))
                .collect::<Vec<_>>();
            bail!(
                "Unresolved {} constant declarations: {}",
                context,
                unresolved.join(", ")
            );
        }
    }

    Ok(resolved_map)
}

fn rename_expr(expr: &mut Expr, renames: &HashMap<String, String>) {
    match expr {
        Expr::BoolLit(_) | Expr::IntLit(_) | Expr::FloatLit(_) => {}
        Expr::LabelRef(_) => {}
        Expr::Ident(name) | Expr::PrimedIdent(name) => {
            if let Some(new_name) = renames.get(name) {
                *name = new_name.clone();
            }
        }
        Expr::UnaryOp { operand, .. } => rename_expr(operand.as_mut(), renames),
        Expr::BinOp { lhs, rhs, .. } => {
            rename_expr(lhs.as_mut(), renames);
            rename_expr(rhs.as_mut(), renames);
        }
        Expr::Ternary {
            cond,
            then_branch,
            else_branch,
        } => {
            rename_expr(cond.as_mut(), renames);
            rename_expr(then_branch.as_mut(), renames);
            rename_expr(else_branch.as_mut(), renames);
        }
        Expr::FuncCall { args, .. } => {
            for arg in args {
                rename_expr(arg.as_mut(), renames);
            }
        }
    }
}

fn rename_box_expr(expr: &mut Box<Expr>, renames: &HashMap<String, String>) {
    rename_expr(expr.as_mut(), renames);
}

fn apply_module_renames(module: &mut Module, renames: &HashMap<String, String>) -> Result<()> {
    for var_decl in &mut module.local_vars {
        if let Some(new_name) = renames.get(&var_decl.name) {
            var_decl.name = new_name.clone();
        } else {
            bail!(format!(
                "Renamed module '{}' doesn't rename the local variable '{}'.",
                module.name, var_decl.name
            ));
        }

        match &mut var_decl.var_type {
            VarType::BoundedInt { lo, hi } => {
                rename_box_expr(lo, renames);
                rename_box_expr(hi, renames);
            }
            VarType::Bool => {}
        }

        rename_box_expr(&mut var_decl.init, renames);
    }

    for command in &mut module.commands {
        for label in &mut command.labels {
            if let Some(new_label) = renames.get(label) {
                *label = new_label.clone();
            }
        }
        rename_box_expr(&mut command.guard, renames);
        for update in &mut command.updates {
            rename_box_expr(&mut update.prob, renames);
            for assignment in &mut update.assignments {
                rename_box_expr(assignment, renames);
            }
        }
    }
    Ok(())
}

fn expand_renamed_modules(model: &mut BasicAst) -> Result<()> {
    if model.renamed_modules.is_empty() {
        return Ok(());
    }

    let mut module_names: HashSet<String> = model.modules.iter().map(|m| m.name.clone()).collect();
    let renamed_modules = std::mem::take(&mut model.renamed_modules);

    for renamed in renamed_modules {
        if module_names.contains(&renamed.name) {
            bail!("Duplicate module declaration '{}'.", renamed.name);
        }

        let mut rename_map = HashMap::new();
        for (from, to) in &renamed.renames {
            if let Some(existing) = rename_map.insert(from.clone(), to.clone()) {
                // allows repeated renames as long as they don't conflict, e.g. [s1=s2, s1=s2] is fine
                if existing != *to {
                    bail!(
                        "Conflicting rename substitution for '{}' in module '{}'.",
                        from,
                        renamed.name
                    );
                }
            }
        }

        let base_module = model
            .modules
            .iter()
            .find(|m| m.name == renamed.base)
            .cloned()
            .ok_or_else(|| {
                anyhow!(
                    "Renamed module '{}' references unknown base module '{}'.",
                    renamed.name,
                    renamed.base
                )
            })?;

        let mut expanded = base_module;
        expanded.name = renamed.name.clone();
        apply_module_renames(&mut expanded, &rename_map)?;

        module_names.insert(expanded.name.clone());
        model.modules.push(expanded);
    }

    Ok(())
}

fn parse_const_overrides(s: &HashMap<String, String>) -> HashMap<String, String> {
    s.clone()
}

fn apply_and_resolve_constants(
    model: &mut BasicAst,
    symbol_types: &HashMap<String, TypeKind>,
    const_overrides: &HashMap<String, String>,
) -> Result<HashMap<String, Expr>> {
    apply_and_resolve_constants_for_decls(
        &mut model.constants,
        symbol_types,
        const_overrides,
        "model",
    )
}

trait PropertyExt {
    fn path_formula_mut(&mut self) -> &mut PathFormula;
}

impl PropertyExt for DTMCProperty {
    fn path_formula_mut(&mut self) -> &mut PathFormula {
        match self {
            DTMCProperty::ProbQuery(p) | DTMCProperty::RewardQuery(p) => p,
        }
    }
}

impl PropertyExt for MDPProperty {
    fn path_formula_mut(&mut self) -> &mut PathFormula {
        match self {
            MDPProperty::MaxProbQuery(p)
            | MDPProperty::MinProbQuery(p)
            | MDPProperty::MaxRewardQuery(p)
            | MDPProperty::MinRewardQuery(p) => p,
        }
    }
}

fn analyze_properties<P: PropertyExt>(
    properties: &mut [P],
    symbol_types: &HashMap<String, TypeKind>,
    constant_values: &HashMap<String, Expr>,
    labels_by_name: &HashMap<String, Box<Expr>>,
    formulas_by_name: &HashMap<String, Box<Expr>>,
) -> Result<()> {
    for property in properties {
        let path = property.path_formula_mut();

        expand_formulas_in_path_formula(path, formulas_by_name)?;
        expand_label_refs_in_path_formula(path, labels_by_name)?;
        fold_path_formula(path, constant_values);
        type_check_path_formula(path, symbol_types)?;

        validate_path_formula_semantics(path, symbol_types)?;
    }

    Ok(())
}

fn validate_path_formula_semantics(
    path: &PathFormula,
    symbol_types: &HashMap<String, TypeKind>,
) -> Result<()> {
    match path {
        PathFormula::Next(phi) => {
            ensure_no_primed_idents(phi, "In X phi")?;
            ensure_type_ok(
                infer_expr_type(phi, symbol_types)? == TypeKind::Bool,
                "Path formula 'X phi' requires bool phi",
            )?;
        }
        PathFormula::Until { lhs, rhs, bound } => {
            analyze_temporal_op(lhs, rhs, bound, "until", symbol_types)?;
        }
        PathFormula::Release { lhs, rhs, bound } => {
            analyze_temporal_op(lhs, rhs, bound, "release", symbol_types)?;
        }
    }
    Ok(())
}

fn analyze_temporal_op(
    lhs: &Expr,
    rhs: &Expr,
    bound: &Option<Box<Expr>>,
    op_name: &str,
    symbol_types: &HashMap<String, TypeKind>,
) -> Result<()> {
    ensure_no_primed_idents(lhs, &format!("In {} lhs formula", op_name))?;
    ensure_no_primed_idents(rhs, &format!("In {} rhs formula", op_name))?;
    ensure_type_ok(
        infer_expr_type(lhs, symbol_types)? == TypeKind::Bool,
        format!("{} lhs formula must be bool", op_name),
    )?;
    ensure_type_ok(
        infer_expr_type(rhs, symbol_types)? == TypeKind::Bool,
        format!("{} rhs formula must be bool", op_name),
    )?;

    if let Some(k) = bound {
        ensure_no_primed_idents(k, &format!("In bounded {} bound expression", op_name))?;
        ensure_type_ok(
            infer_expr_type(k, symbol_types)? == TypeKind::Int,
            format!("Bounded-{} bound must have int type", op_name),
        )?;
        ensure_type_ok(
            matches!(k.as_ref(), Expr::IntLit(v) if *v >= 0),
            format!(
                "Bounded-{} bound must fold to a non-negative integer literal",
                op_name
            ),
        )?;
    }
    Ok(())
}

fn analyze_labels(
    labels: &mut [LabelDecl],
    symbol_types: &HashMap<String, TypeKind>,
    constant_values: &HashMap<String, Expr>,
) -> Result<HashMap<String, Box<Expr>>> {
    let mut labels_by_name = HashMap::new();
    for label in labels.iter() {
        if labels_by_name
            .insert(label.name.clone(), label.expr.clone())
            .is_some()
        {
            bail!("Duplicate label declaration '\"{}\"'.", label.name);
        }
    }

    for label in labels.iter_mut() {
        fold_box_expr(&mut label.expr, constant_values);
    }

    for label in labels.iter_mut() {
        expand_label_refs_in_box_expr(&mut label.expr, &labels_by_name)
            .map_err(|e| anyhow!("In label '\"{}\"': {}", label.name, e))?;
        type_check_expr(&label.expr, symbol_types)
            .map_err(|e| anyhow!("In label '\"{}\"': {}", label.name, e))?;
        ensure_no_primed_idents(&label.expr, &format!("In label '\"{}\"'", label.name))?;
        ensure_type_ok(
            infer_expr_type(&label.expr, symbol_types)? == TypeKind::Bool,
            format!("Label '\"{}\"' must have bool type", label.name),
        )?;
    }

    Ok(labels
        .iter()
        .map(|label| (label.name.clone(), label.expr.clone()))
        .collect())
}

/// Type-checks all state-formula expressions contained in a path formula.
///
/// This pass focuses only on expression typing and returns context-rich error messages.
fn type_check_path_formula(
    path: &PathFormula,
    symbol_types: &HashMap<String, TypeKind>,
) -> Result<()> {
    match path {
        PathFormula::Next(phi) => {
            type_check_expr(phi, symbol_types).map_err(|e| anyhow!("In X phi expression: {}", e))
        }
        PathFormula::Until { lhs, rhs, bound } => {
            type_check_expr(lhs, symbol_types)
                .map_err(|e| anyhow!("In until lhs expression: {}", e))?;
            type_check_expr(rhs, symbol_types)
                .map_err(|e| anyhow!("In until rhs expression: {}", e))?;
            if let Some(k) = bound {
                type_check_expr(k, symbol_types)
                    .map_err(|e| anyhow!("In bounded-until bound expression: {}", e))?;
            }
            Ok(())
        }
        PathFormula::Release { lhs, rhs, bound } => {
            type_check_expr(lhs, symbol_types)
                .map_err(|e| anyhow!("In release lhs expression: {}", e))?;
            type_check_expr(rhs, symbol_types)
                .map_err(|e| anyhow!("In release rhs expression: {}", e))?;
            if let Some(k) = bound {
                type_check_expr(k, symbol_types)
                    .map_err(|e| anyhow!("In bounded-release bound expression: {}", e))?;
            }
            Ok(())
        }
    }
}

/// Type-checks one expression against the current symbol table.
fn type_check_expr(expr: &Expr, symbol_types: &HashMap<String, TypeKind>) -> Result<()> {
    infer_expr_type(expr, symbol_types).map(|_| ())
}

/// Analyze and normalize a DTMC/MDP AST before symbolic translation.
pub fn analyse_basic_model(
    model: &mut BasicAst,
    const_overrides: &HashMap<String, String>,
) -> Result<BasicModelInfo> {
    let (info, _, _, _, _) = analyse_common_model(model, const_overrides, false)?;
    Ok(info)
}

#[allow(clippy::type_complexity)]
fn analyse_common_model(
    model: &mut BasicAst,
    const_overrides: &HashMap<String, String>,
    is_csg: bool,
) -> Result<(
    BasicModelInfo,
    HashMap<String, TypeKind>,
    HashMap<String, Expr>,
    HashMap<String, Box<Expr>>,
    HashMap<String, Box<Expr>>,
)> {
    let formulas_by_name = build_and_expand_model_formulas(model)?;
    expand_renamed_modules(model)?;

    let const_overrides = parse_const_overrides(const_overrides);

    let mut symbol_types: HashMap<String, TypeKind> = HashMap::new();
    for (name, decl) in &model.constants {
        if formulas_by_name.contains_key(name) {
            bail!("Constant '{}' collides with formula declaration.", name);
        }
        if symbol_types
            .insert(name.clone(), const_type_to_kind(&decl.const_type))
            .is_some()
        {
            bail!("Duplicate constant declaration '{}'.", name);
        }
    }

    for module in &model.modules {
        for var_decl in &module.local_vars {
            if formulas_by_name.contains_key(&var_decl.name) {
                bail!(
                    "Local variable '{}' collides with formula declaration.",
                    var_decl.name
                );
            }
            let kind = var_type_to_kind(&var_decl.var_type);
            if symbol_types.insert(var_decl.name.clone(), kind).is_some() {
                bail!("Duplicate symbol declaration '{}'.", var_decl.name);
            }
        }
    }

    for name in const_overrides.keys() {
        if !model.constants.iter().any(|(n, _)| n == name) {
            bail!("Unknown constant in --const override: '{}'", name);
        }
    }

    let constant_values = apply_and_resolve_constants(model, &symbol_types, &const_overrides)?;

    for module in &mut model.modules {
        let owned_vars: HashSet<String> =
            module.local_vars.iter().map(|v| v.name.clone()).collect();

        for var_decl in &mut module.local_vars {
            let mut folded_bounds: Option<(i32, i32)> = None;
            match &mut var_decl.var_type {
                VarType::BoundedInt { lo, hi } => {
                    ensure_no_primed_idents(lo, &format!("In lower bound of '{}'", var_decl.name))?;
                    ensure_no_primed_idents(hi, &format!("In upper bound of '{}'", var_decl.name))?;
                    fold_box_expr(lo, &constant_values);
                    fold_box_expr(hi, &constant_values);
                    type_check_expr(lo, &symbol_types)
                        .map_err(|e| anyhow!("In lower bound of '{}': {}", var_decl.name, e))?;
                    type_check_expr(hi, &symbol_types)
                        .map_err(|e| anyhow!("In upper bound of '{}': {}", var_decl.name, e))?;
                    ensure_type_ok(
                        matches!(lo.as_ref(), Expr::IntLit(_))
                            && matches!(hi.as_ref(), Expr::IntLit(_)),
                        format!(
                            "Bounds of variable '{}' must fold to integer literals",
                            var_decl.name
                        ),
                    )?;

                    let (lo_val, hi_val) = match (lo.as_ref(), hi.as_ref()) {
                        (Expr::IntLit(lo_val), Expr::IntLit(hi_val)) => (*lo_val, *hi_val),
                        _ => unreachable!("bounds must be folded integer literals"),
                    };
                    ensure_type_ok(
                        lo_val <= hi_val,
                        format!(
                            "Invalid bounds for '{}': lower bound {} exceeds upper bound {}",
                            var_decl.name, lo_val, hi_val
                        ),
                    )?;
                    folded_bounds = Some((lo_val, hi_val));
                }
                VarType::Bool => {}
            }

            ensure_no_primed_idents(
                &var_decl.init,
                &format!("In init expression of '{}'", var_decl.name),
            )?;
            fold_box_expr(&mut var_decl.init, &constant_values);
            type_check_expr(&var_decl.init, &symbol_types)
                .map_err(|e| anyhow!("In init expression of '{}': {}", var_decl.name, e))?;

            let init_ty = infer_expr_type(&var_decl.init, &symbol_types)?;
            let decl_ty = var_type_to_kind(&var_decl.var_type);
            ensure_type_ok(
                init_ty == decl_ty,
                format!(
                    "Type error in init of '{}': expected {}, found {}",
                    var_decl.name,
                    decl_ty.as_str(),
                    init_ty.as_str()
                ),
            )?;

            if let Some((lo, hi)) = folded_bounds {
                let init_val = match var_decl.init.as_ref() {
                    Expr::IntLit(v) => *v,
                    _ => unreachable!("bounded int init must be an int literal after folding"),
                };
                ensure_type_ok(
                    init_val >= lo && init_val <= hi,
                    format!(
                        "Initial value of '{}' out of bounds: {} not in [{}..{}]",
                        var_decl.name, init_val, lo, hi
                    ),
                )?;
            }
        }

        for command in &mut module.commands {
            ensure_no_primed_idents(
                &command.guard,
                &format!("In guard of module '{}'", module.name),
            )?;
            fold_box_expr(&mut command.guard, &constant_values);
            type_check_expr(&command.guard, &symbol_types)
                .map_err(|e| anyhow!("In guard of module '{}': {}", module.name, e))?;
            ensure_type_ok(
                infer_expr_type(&command.guard, &symbol_types)? == TypeKind::Bool,
                format!("Guard in module '{}' must have type bool", module.name),
            )?;

            for update in &mut command.updates {
                ensure_no_primed_idents(
                    &update.prob,
                    &format!("In probability expression of module '{}'", module.name),
                )?;
                fold_box_expr(&mut update.prob, &constant_values);
                type_check_expr(&update.prob, &symbol_types)
                    .map_err(|e| anyhow!("In probability expression: {}", e))?;
                let prob_ty = infer_expr_type(&update.prob, &symbol_types)?;
                ensure_type_ok(
                    prob_ty == TypeKind::Int || prob_ty == TypeKind::Float,
                    "Probability expressions must be int or float",
                )?;

                let mut assigned_targets: HashSet<String> = HashSet::new();
                for assignment in &mut update.assignments {
                    fold_box_expr(assignment, &constant_values);
                    type_check_expr(assignment, &symbol_types)
                        .map_err(|e| anyhow!("In assignment expression: {}", e))?;

                    if let Expr::BinOp {
                        lhs,
                        op: BinOp::Eq,
                        rhs,
                    } = assignment.as_ref()
                        && let Expr::PrimedIdent(name) = lhs.as_ref()
                    {
                        if !owned_vars.contains(name) {
                            bail!(
                                "Module '{}' cannot modify variable '{}' owned by another module.",
                                module.name,
                                name
                            );
                        }
                        if !assigned_targets.insert(name.clone()) {
                            bail!(
                                "Duplicate assignment to variable '{}' within the same update of module '{}'.",
                                name,
                                module.name
                            );
                        }
                        if !is_csg {
                            ensure_no_primed_idents(
                                rhs,
                                &format!(
                                    "In assignment RHS for '{}' in module '{}'",
                                    name, module.name
                                ),
                            )?;
                        } else if contains_primed_ident(rhs, name) {
                            bail!(
                                "Cyclic self-dependency on primed variable '{}'' in module '{}'.",
                                name,
                                module.name
                            );
                        }
                        let lhs_ty = symbol_types
                            .get(name)
                            .copied()
                            .ok_or_else(|| anyhow!("Unknown assignment target '{}'", name))?;
                        let rhs_ty = infer_expr_type(rhs, &symbol_types)?;
                        ensure_type_ok(
                            lhs_ty == rhs_ty,
                            format!(
                                "Assignment type mismatch for '{}': lhs {}, rhs {}",
                                name,
                                lhs_ty.as_str(),
                                rhs_ty.as_str()
                            ),
                        )?;
                    }
                }
            }
        }
    }

    let labels_by_name = analyze_labels(&mut model.labels, &symbol_types, &constant_values)?;

    let mut explicit_actions: Vec<String> = Vec::new();
    let mut synchronisation_actions: HashMap<String, Vec<String>> = HashMap::new();
    let mut async_cmd_counts: HashMap<String, usize> = HashMap::new();
    let mut act_cmd_counts: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut local_variables: HashMap<String, String> = HashMap::new();
    let mut var_bounds: HashMap<String, (i32, i32)> = HashMap::new();

    for module in &model.modules {
        if !is_csg {
            for command in &module.commands {
                match command.labels.as_slice() {
                    [] => {
                        *async_cmd_counts.entry(module.name.clone()).or_insert(0) += 1;
                    }
                    [action] => {
                        if let Some(modules) = synchronisation_actions.get_mut(action) {
                            if modules.last() != Some(&module.name) {
                                modules.push(module.name.clone());
                            }
                        } else {
                            explicit_actions.push(action.clone());
                            synchronisation_actions
                                .insert(action.clone(), vec![module.name.clone()]);
                        }
                        *act_cmd_counts
                            .entry(action.clone())
                            .or_default()
                            .entry(module.name.clone())
                            .or_insert(0) += 1;
                    }
                    _ => {
                        bail!(
                            "Multiple action labels on a single command are not supported: {:?}",
                            command.labels
                        );
                    }
                }
            }
        }

        for var_decl in &module.local_vars {
            if local_variables.contains_key(&var_decl.name) {
                bail!(
                    "Local variable '{}' is declared in multiple modules: {:?} {:?}",
                    var_decl.name,
                    local_variables.get(&var_decl.name).unwrap(),
                    module.name
                );
            }
            local_variables.insert(var_decl.name.clone(), module.name.clone());
            match &var_decl.var_type {
                VarType::BoundedInt { lo, hi } => {
                    if let (Expr::IntLit(lo_val), Expr::IntLit(hi_val)) = (&**lo, &**hi) {
                        var_bounds.insert(var_decl.name.clone(), (*lo_val, *hi_val));
                    } else {
                        bail!(
                            "Bounds of variable '{}' must be integer literals: {:?} {:?}",
                            var_decl.name,
                            lo,
                            hi
                        );
                    }
                }
                VarType::Bool => {
                    var_bounds.insert(var_decl.name.clone(), (0, 1));
                }
            }
        }
    }

    let info = BasicModelInfo {
        module_names: model.modules.iter().map(|m| m.name.clone()).collect(),
        explicit_actions,
        modules_of_act: synchronisation_actions,
        async_cmd_counts,
        act_cmd_counts,
        module_of_var: local_variables,
        var_bounds,
    };

    Ok((
        info,
        symbol_types,
        constant_values,
        labels_by_name,
        formulas_by_name,
    ))
}
