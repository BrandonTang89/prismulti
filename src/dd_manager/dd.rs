//! Safe, typed wrappers around Sylvan BDD and MTBDD (ADD) operations.
//!
//! Callers are responsible for protecting argument nodes and rooting returned
//! nodes across subsequent Sylvan calls (see crate-level DD usage notes).

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

use sylvan_sys_prismulti::bdd::Sylvan_restrict;
use sylvan_sys_prismulti::{BDD, MTBDD, SYLVAN_FALSE, SYLVAN_INVALID, SYLVAN_TRUE};
use sylvan_sys_prismulti::{
    bdd::{
        Sylvan_and, Sylvan_and_exists, Sylvan_compose, Sylvan_equiv, Sylvan_exists, Sylvan_not,
        Sylvan_or, Sylvan_xor,
    },
    lace::{Lace_parallel_for, Task, WorkerP},
    mtbdd::{
        MTBDD_APPLY_OP, MTBDD_UAPPLY_OP, Sylvan_high, Sylvan_ithvar, Sylvan_low, Sylvan_map_add,
        Sylvan_map_empty, Sylvan_mtbdd_abstract_max, Sylvan_mtbdd_abstract_min,
        Sylvan_mtbdd_abstract_plus, Sylvan_mtbdd_and_abstract_plus, Sylvan_mtbdd_apply,
        Sylvan_mtbdd_applyp, Sylvan_mtbdd_comp, Sylvan_mtbdd_compose, Sylvan_mtbdd_double,
        Sylvan_mtbdd_equal_norm_d, Sylvan_mtbdd_getdouble, Sylvan_mtbdd_hascomp,
        Sylvan_mtbdd_isleaf, Sylvan_mtbdd_ite, Sylvan_mtbdd_ithvar, Sylvan_mtbdd_max,
        Sylvan_mtbdd_min, Sylvan_mtbdd_minus, Sylvan_mtbdd_nodecount, Sylvan_mtbdd_plus,
        Sylvan_mtbdd_refs_pop, Sylvan_mtbdd_refs_push, Sylvan_mtbdd_satcount,
        Sylvan_mtbdd_strict_threshold_double, Sylvan_mtbdd_times, Sylvan_mtbdd_uapply,
        Sylvan_set_add, Sylvan_set_empty, Sylvan_var,
    },
};

use crate::dd_manager::{AddNode, AddStats, BDDVAR, BddMap, BddNode, DDManager, EPS, VarSet};
use crate::{protected_add, protected_bdd};

#[inline]
fn must_node(n: MTBDD, op: &str) -> MTBDD {
    debug_assert!(n != SYLVAN_INVALID, "Sylvan returned INVALID in {op}");
    n
}

#[inline]
fn is_complemented(node: MTBDD) -> bool {
    unsafe { Sylvan_mtbdd_hascomp(node) != 0 }
}

#[inline]
fn regular_node(node: MTBDD) -> MTBDD {
    if is_complemented(node) {
        unsafe { Sylvan_mtbdd_comp(node) }
    } else {
        node
    }
}

#[inline]
fn leaf_to_f64(node: MTBDD) -> f64 {
    if node == SYLVAN_FALSE {
        0.0
    } else if node == SYLVAN_TRUE {
        1.0
    } else {
        unsafe { Sylvan_mtbdd_getdouble(node) }
    }
}

extern "C" fn mtbdd_divide_op(
    _w: *mut WorkerP,
    _t: *mut Task,
    a: *mut MTBDD,
    b: *mut MTBDD,
) -> MTBDD {
    unsafe {
        let lhs = *a;
        let rhs = *b;
        if Sylvan_mtbdd_isleaf(lhs) != 0 && Sylvan_mtbdd_isleaf(rhs) != 0 {
            let lv = leaf_to_f64(lhs);
            let rv = leaf_to_f64(rhs);
            if lv == 0.0 && rv == 0.0 {
                return Sylvan_mtbdd_double(0.0);
            }
            return Sylvan_mtbdd_double(lv / rv);
        }
        SYLVAN_INVALID
    }
}

extern "C" fn mtbdd_pow_op(_w: *mut WorkerP, _t: *mut Task, a: *mut MTBDD, b: *mut MTBDD) -> MTBDD {
    unsafe {
        let lhs = *a;
        let rhs = *b;
        if Sylvan_mtbdd_isleaf(lhs) != 0 && Sylvan_mtbdd_isleaf(rhs) != 0 {
            let lv = leaf_to_f64(lhs);
            let rv = leaf_to_f64(rhs);
            return Sylvan_mtbdd_double(lv.powf(rv));
        }
        SYLVAN_INVALID
    }
}

extern "C" fn mtbdd_floor_uop(_w: *mut WorkerP, _t: *mut Task, a: MTBDD, _param: usize) -> MTBDD {
    unsafe {
        if Sylvan_mtbdd_isleaf(a) != 0 {
            return Sylvan_mtbdd_double(leaf_to_f64(a).floor());
        }
        SYLVAN_INVALID
    }
}

extern "C" fn mtbdd_mod_op(_w: *mut WorkerP, _t: *mut Task, a: *mut MTBDD, b: *mut MTBDD) -> MTBDD {
    unsafe {
        let lhs = *a;
        let rhs = *b;
        if Sylvan_mtbdd_isleaf(lhs) != 0 && Sylvan_mtbdd_isleaf(rhs) != 0 {
            let lv = leaf_to_f64(lhs);
            let rv = leaf_to_f64(rhs);
            let rhs_i = rv.trunc() as i64;
            if rhs_i == 0 {
                return Sylvan_mtbdd_double(0.0);
            }
            let lhs_i = lv.trunc() as i64;
            return Sylvan_mtbdd_double(lhs_i.rem_euclid(rhs_i) as f64);
        }
        SYLVAN_INVALID
    }
}

struct SubstituteCtx {
    sentinel: MTBDD,
    first_act_var: BDDVAR,
    replacements: *const HashMap<AddNode, f64>,
}

static SUBSTITUTE_CTX: AtomicPtr<SubstituteCtx> = AtomicPtr::new(std::ptr::null_mut());
static SUBSTITUTE_EPOCH: AtomicUsize = AtomicUsize::new(1);

struct ResetSubstituteCtxGuard;
impl Drop for ResetSubstituteCtxGuard {
    fn drop(&mut self) {
        SUBSTITUTE_CTX.store(std::ptr::null_mut(), Ordering::Release);
    }
}

extern "C" fn mtbdd_substitute_uop(
    _w: *mut WorkerP,
    _t: *mut Task,
    u: MTBDD,
    _param: usize,
) -> MTBDD {
    let ctx_ptr = SUBSTITUTE_CTX.load(Ordering::Acquire);
    debug_assert!(!ctx_ptr.is_null());
    let ctx = unsafe { &*ctx_ptr };
    if u == ctx.sentinel {
        return unsafe { Sylvan_mtbdd_double(0.0) };
    }
    if unsafe { Sylvan_mtbdd_isleaf(u) != 0 } {
        return u;
    }
    debug_assert!(!is_complemented(u));
    let var = unsafe { Sylvan_var(u) };
    if var >= ctx.first_act_var {
        let map = unsafe { &*ctx.replacements };
        let val = *map
            .get(&AddNode(u))
            .expect("action-subtree root missing from substitution map");
        return unsafe { Sylvan_mtbdd_double(val) };
    }
    SYLVAN_INVALID
}

/// Executes `f` on a Lace worker thread so any internal Sylvan `mtbdd_refs_push`
/// triggered during GC runs on a Lace worker and is scanned by `mtbdd_refs_mark`.
///
/// `f` must not panic and must not return `SYLVAN_INVALID`.
fn run_on_lace_worker<F>(f: F) -> MTBDD
where
    F: FnOnce() -> MTBDD,
{
    extern "C" fn trampoline<F: FnOnce() -> MTBDD>(
        _w: *mut WorkerP,
        _t: *mut Task,
        _a: *mut MTBDD,
        _b: *mut MTBDD,
        param: usize,
    ) -> MTBDD {
        let slot = unsafe { &mut *(param as *mut Option<F>) };
        let f = slot.take().expect("Lace trampoline executes once");
        f()
    }

    let mut slot = Some(f);
    let param = (&mut slot as *mut Option<F>) as usize;
    unsafe { Sylvan_mtbdd_applyp(SYLVAN_FALSE, SYLVAN_FALSE, param, trampoline::<F>, 0) }
}

extern "C" fn mtbdd_restrict_op(
    _w: *mut WorkerP,
    _t: *mut Task,
    a: *mut MTBDD,
    b: *mut MTBDD,
) -> MTBDD {
    unsafe {
        let f = *a;
        let c = *b;

        if c == SYLVAN_TRUE {
            return f;
        }
        if c == SYLVAN_FALSE {
            return Sylvan_mtbdd_double(0.0);
        }
        if Sylvan_mtbdd_isleaf(f) != 0 {
            return f;
        }

        let vf = Sylvan_var(f);
        let vc = Sylvan_var(regular_node(c));

        if vc < vf {
            let c_low = Sylvan_low(c);
            let c_high = Sylvan_high(c);
            let new_c = Sylvan_or(c_low, c_high);
            if new_c == SYLVAN_TRUE {
                return f;
            }
            Sylvan_mtbdd_refs_push(new_c);
            let res = Sylvan_mtbdd_apply(f, new_c, mtbdd_restrict_op);
            Sylvan_mtbdd_refs_pop(1);
            return res;
        }

        if vc == vf {
            let c_low = Sylvan_low(c);
            let c_high = Sylvan_high(c);
            if c_low == SYLVAN_FALSE {
                return Sylvan_mtbdd_apply(Sylvan_high(f), c_high, mtbdd_restrict_op);
            }
            if c_high == SYLVAN_FALSE {
                return Sylvan_mtbdd_apply(Sylvan_low(f), c_low, mtbdd_restrict_op);
            }
        }

        SYLVAN_INVALID
    }
}

#[inline]
fn var_label(var_index: BDDVAR, labels: &HashMap<BDDVAR, String>) -> String {
    labels
        .get(&var_index)
        .cloned()
        .unwrap_or_else(|| format!("x{}", var_index))
}

#[inline]
fn intern_id(ids: &mut HashMap<MTBDD, usize>, next_id: &mut usize, n: MTBDD) -> usize {
    *ids.entry(n).or_insert_with(|| {
        let id = *next_id;
        *next_id += 1;
        id
    })
}

/// Creates a Sylvan variable set from the given DD variable indices.
pub fn var_set_from_indices(vars: &[BDDVAR]) -> VarSet {
    let mut sorted = vars.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        return var_set_empty();
    }

    let set = run_on_lace_worker(|| unsafe {
        let mut acc = Sylvan_set_empty();
        for &var in sorted.iter().rev() {
            Sylvan_mtbdd_refs_push(acc);
            acc = Sylvan_set_add(acc, var);
            Sylvan_mtbdd_refs_pop(1);
        }
        acc
    });
    VarSet(must_node(set, "var_set_from_indices"))
}

/// Returns the empty variable set.
pub fn var_set_empty() -> VarSet {
    VarSet(must_node(unsafe { Sylvan_set_empty() }, "Sylvan_set_empty"))
}

/// Returns the empty variable substitution map.
pub fn bdd_map_empty() -> BddMap {
    BddMap(must_node(unsafe { Sylvan_map_empty() }, "Sylvan_map_empty"))
}

/// Builds a bidirectional swap map between aligned `x` and `y` indices.
///
/// Each `(x[i], y[i])` pair is inserted both as `x -> y` and `y -> x`.
pub fn build_swap_map(mgr: &DDManager, x: &[BDDVAR], y: &[BDDVAR]) -> BddMap {
    let mut pairs: Vec<(BDDVAR, BDDVAR)> = Vec::with_capacity(x.len().min(y.len()) * 2);
    for (&xi, &yi) in x.iter().zip(y.iter()) {
        assert!(xi < mgr.next_var_index);
        assert!(yi < mgr.next_var_index);
        pairs.push((xi, yi));
        pairs.push((yi, xi));
    }
    // Insert in descending key order so Sylvan_map_add hits its O(1) prepend branch.
    pairs.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));

    let map = run_on_lace_worker(|| unsafe {
        let mut acc = Sylvan_map_empty();
        for &(key, target_var) in &pairs {
            Sylvan_mtbdd_refs_push(acc);
            let target_bdd = Sylvan_ithvar(target_var);
            Sylvan_mtbdd_refs_push(target_bdd);
            acc = Sylvan_map_add(acc, key, target_bdd);
            Sylvan_mtbdd_refs_pop(2);
        }
        acc
    });
    BddMap(must_node(map, "build_swap_map"))
}

/// Reads the variable index for a non-terminal DD node.
///
/// Returns `BDDVAR::MAX` for terminal nodes.
pub fn read_var_index(node: MTBDD) -> BDDVAR {
    if is_constant(node) {
        BDDVAR::MAX
    } else {
        unsafe { Sylvan_var(regular_node(node)) }
    }
}

/// Returns the high/then successor for a non-terminal DD node.
///
/// For terminals this returns the terminal itself (regularized).
pub fn read_then(node: MTBDD) -> MTBDD {
    if is_constant(node) {
        regular_node(node)
    } else {
        must_node(unsafe { Sylvan_high(node) }, "Sylvan_high")
    }
}

/// Returns the low/else successor for a non-terminal DD node.
///
/// For terminals this returns the terminal itself (regularized).
pub fn read_else(node: MTBDD) -> MTBDD {
    if is_constant(node) {
        regular_node(node)
    } else {
        must_node(unsafe { Sylvan_low(node) }, "Sylvan_low")
    }
}

/// Returns whether the node is a terminal (leaf) node.
pub fn is_constant(node: MTBDD) -> bool {
    unsafe { Sylvan_mtbdd_isleaf(regular_node(node)) != 0 }
}

/// Returns the scalar value for a terminal ADD/BDD node.
///
/// `None` is returned for non-terminal nodes.
pub fn add_value(node: MTBDD) -> Option<f64> {
    if !is_constant(node) {
        return None;
    }
    if node == SYLVAN_FALSE {
        return Some(0.0);
    }
    if node == SYLVAN_TRUE {
        return Some(1.0);
    }

    let v = leaf_to_f64(regular_node(node));
    if is_complemented(node) {
        Some(1.0 - v)
    } else {
        Some(v)
    }
}

/// Evaluates an ADD by following branches from a full Boolean assignment.
///
/// `inputs[var] == 0` takes the else edge, otherwise the then edge.
pub fn add_eval_value(mgr: &DDManager, f: AddNode, inputs: &[i32]) -> f64 {
    let required = mgr.var_count();
    assert!(
        inputs.len() >= required,
        "inputs length {} smaller than DD var count {}",
        inputs.len(),
        required
    );

    let mut node = f.0;
    loop {
        if is_constant(node) {
            return add_value(node).expect("evaluation must end in constant terminal");
        }
        let var_index = read_var_index(node) as usize;
        node = if inputs[var_index] == 0 {
            read_else(node)
        } else {
            read_then(node)
        };
    }
}

/// Extracts one satisfying assignment by preferring else-edges first.
///
/// Returns `None` when the root is unsatisfiable (`false`).
pub fn extract_leftmost_path_from_bdd(mgr: &DDManager, root: BddNode) -> Option<Vec<i32>> {
    let mut inputs = vec![0_i32; mgr.var_count()];
    let zero = bdd_zero().0;
    let mut node = root.0;

    loop {
        if is_constant(node) {
            return if node == zero { None } else { Some(inputs) };
        }

        let var_index = read_var_index(node) as usize;
        let else_node = read_else(node);
        if else_node != zero {
            inputs[var_index] = 0;
            node = else_node;
            continue;
        }

        let then_node = read_then(node);
        inputs[var_index] = 1;
        node = then_node;
    }
}

/// Returns the Boolean constant `true`.
#[inline]
pub fn bdd_one() -> BddNode {
    BddNode(SYLVAN_TRUE)
}

/// Returns the Boolean constant `false`.
pub fn bdd_zero() -> BddNode {
    BddNode(SYLVAN_FALSE)
}

/// Returns the numeric constant `0.0` as an ADD leaf.
pub fn add_zero() -> AddNode {
    add_const(0.0)
}

/// Returns a numeric constant ADD leaf.
pub fn add_const(value: f64) -> AddNode {
    let node = run_on_lace_worker(|| unsafe { Sylvan_mtbdd_double(value) });
    AddNode(must_node(node, "Sylvan_mtbdd_double"))
}

/// Returns the BDD variable node for `var_index`.
pub fn bdd_var(mgr: &DDManager, var_index: BDDVAR) -> BddNode {
    assert!(var_index < mgr.next_var_index);
    let node = run_on_lace_worker(|| unsafe { Sylvan_ithvar(var_index) });
    BddNode(must_node(node, "Sylvan_ithvar"))
}

/// Returns the ADD variable node for `var_index`.
pub fn add_var(mgr: &DDManager, var_index: BDDVAR) -> AddNode {
    assert!(var_index < mgr.next_var_index);
    let node = run_on_lace_worker(|| unsafe { Sylvan_mtbdd_ithvar(var_index) });
    AddNode(must_node(node, "Sylvan_mtbdd_ithvar"))
}

/// Computes Boolean negation.
pub fn bdd_not(a: BddNode) -> BddNode {
    BddNode(must_node(unsafe { Sylvan_not(a.0) }, "Sylvan_not"))
}

/// Computes Boolean equivalence (`a == b`).
pub fn bdd_equals(a: BddNode, b: BddNode) -> BddNode {
    BddNode(must_node(unsafe { Sylvan_equiv(a.0, b.0) }, "Sylvan_equiv"))
}

/// Computes Boolean inequality (`a XOR b`).
pub fn bdd_nequals(a: BddNode, b: BddNode) -> BddNode {
    BddNode(must_node(unsafe { Sylvan_xor(a.0, b.0) }, "Sylvan_xor"))
}

/// Computes conjunction (`a AND b`).
pub fn bdd_and(a: BddNode, b: BddNode) -> BddNode {
    BddNode(must_node(unsafe { Sylvan_and(a.0, b.0) }, "Sylvan_and"))
}

/// Computes disjunction (`a OR b`).
pub fn bdd_or(a: BddNode, b: BddNode) -> BddNode {
    BddNode(must_node(unsafe { Sylvan_or(a.0, b.0) }, "Sylvan_or"))
}

/// Computes Boolean implication (`a => b`, i.e., `!a | b`).
pub fn bdd_implies(a: BddNode, b: BddNode) -> BddNode {
    protected_bdd!(not_a, bdd_not(a));
    bdd_or(not_a.get(), b)
}

/// Existentially abstracts all variables in `vars` from `a`.
pub fn bdd_exists_abstract(a: BddNode, vars: VarSet) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_exists(a.0, vars.0) },
        "Sylvan_exists",
    ))
}

/// Universally abstracts all variables in `vars` from `a` (`!Exists vars. !a`).
pub fn bdd_forall_abstract(a: BddNode, vars: VarSet) -> BddNode {
    protected_bdd!(not_a, bdd_not(a));
    protected_bdd!(ex, bdd_exists_abstract(not_a.get(), vars));
    bdd_not(ex.get())
}

/// Computes `(f AND g)` and then existentially abstracts `vars`.
pub fn bdd_and_then_existsabs(f: BddNode, g: BddNode, vars: VarSet) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_and_exists(f.0, g.0, vars.0) },
        "Sylvan_and_exists",
    ))
}

/// Computes `ForAll vars. (a => b)` via fused `!(Exists vars. (a & !b))`.
///
/// Works identically when `vars` is empty (`a => b`).
pub fn bdd_implies_then_forallabs(a: BddNode, b: BddNode, vars: VarSet) -> BddNode {
    protected_bdd!(not_b, bdd_not(b));
    protected_bdd!(counterexample, bdd_and_then_existsabs(a, not_b.get(), vars));
    bdd_not(counterexample.get())
}

/// Renames variables in a BDD according to `swap_map`.
pub fn bdd_swap_variables(f: BddNode, swap_map: BddMap) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_compose(f.0, swap_map.0) },
        "Sylvan_compose",
    ))
}

/// Renames variables in an ADD according to `swap_map`.
pub fn add_swap_vars(f: AddNode, swap_map: BddMap) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_compose(f.0, swap_map.0) },
        "Sylvan_mtbdd_compose",
    ))
}

/// Matrix-style multiply with summation over `vars`.
///
/// This is the ADD primitive `and_abstract_plus` used for symbolic linear algebra.
pub fn add_matrix_multiply(a: AddNode, b: AddNode, vars: VarSet) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_and_abstract_plus(a.0, b.0, vars.0) },
        "Sylvan_mtbdd_and_abstract_plus",
    ))
}

/// Composes a BDD with a variable substitution map.
pub fn bdd_compose_with_map(f: BddNode, map: BddMap) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_compose(f.0, map.0) },
        "Sylvan_compose",
    ))
}

/// Composes an ADD with a variable substitution map.
pub fn add_compose_with_map(f: AddNode, map: BddMap) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_compose(f.0, map.0) },
        "Sylvan_mtbdd_compose",
    ))
}

/// Pointwise addition of two ADDs.
pub fn add_plus(a: AddNode, b: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_plus(a.0, b.0) },
        "Sylvan_mtbdd_plus",
    ))
}

/// Pointwise subtraction of two ADDs.
pub fn add_minus(a: AddNode, b: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_minus(a.0, b.0) },
        "Sylvan_mtbdd_minus",
    ))
}

/// Pointwise multiplication of two ADDs.
pub fn add_times(a: AddNode, b: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_times(a.0, b.0) },
        "Sylvan_mtbdd_times",
    ))
}

/// Pointwise division of two ADDs (`0.0 / 0.0 == 0.0`).
///
/// Division is implemented via a custom Sylvan `apply` callback.
pub fn add_divide(a: AddNode, b: AddNode) -> AddNode {
    let op: MTBDD_APPLY_OP = mtbdd_divide_op;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_apply(a.0, b.0, op) },
        "Sylvan_mtbdd_apply(divide)",
    ))
}

/// Pointwise minimum of two ADDs.
pub fn add_min(a: AddNode, b: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_min(a.0, b.0) },
        "Sylvan_mtbdd_min",
    ))
}

/// Pointwise maximum of two ADDs.
pub fn add_max(a: AddNode, b: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_max(a.0, b.0) },
        "Sylvan_mtbdd_max",
    ))
}

/// Pointwise exponentiation `a.powf(b)` of two ADDs.
pub fn add_pow(a: AddNode, b: AddNode) -> AddNode {
    let op: MTBDD_APPLY_OP = mtbdd_pow_op;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_apply(a.0, b.0, op) },
        "Sylvan_mtbdd_apply(pow)",
    ))
}

/// Pointwise `floor(a)` of an ADD via Lace-parallel `Sylvan_mtbdd_uapply`.
pub fn add_floor(a: AddNode) -> AddNode {
    let op: MTBDD_UAPPLY_OP = mtbdd_floor_uop;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_uapply(a.0, op, 0) },
        "Sylvan_mtbdd_uapply(floor)",
    ))
}

/// Pointwise Euclidean integer modulo `mod(a, b)` of two ADDs (`mod(a, 0) == 0.0`).
pub fn add_mod(a: AddNode, b: AddNode) -> AddNode {
    let op: MTBDD_APPLY_OP = mtbdd_mod_op;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_apply(a.0, b.0, op) },
        "Sylvan_mtbdd_apply(mod)",
    ))
}

/// Summary statistics collected in a single read-only DAG traversal of an ADD's leaves.
#[derive(Clone, Copy, Debug)]
pub struct AddLeafStats {
    /// Minimum finite leaf value (or `f64::INFINITY` if no finite leaves exist).
    pub min: f64,
    /// Maximum finite leaf value (or `f64::NEG_INFINITY` if no finite leaves exist).
    pub max: f64,
    /// Minimum strictly positive (`> 0.0`) finite leaf value (or `f64::INFINITY` if none exist).
    pub min_positive: f64,
    /// `true` if any leaf in the ADD is `NaN`, `+inf`, or `-inf`.
    pub has_non_finite: bool,
}

/// Computes min, max, minimum strictly positive value, and finiteness across all leaves of `root`.
///
/// Performs only read-only node lookups (no Sylvan allocations or GC).
pub fn add_leaf_stats(root: AddNode) -> AddLeafStats {
    let mut stats = AddLeafStats {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        min_positive: f64::INFINITY,
        has_non_finite: false,
    };

    foreach_node(root.0, |node| {
        if !is_constant(node) {
            return;
        }
        let val = leaf_to_f64(node);
        if !val.is_finite() {
            stats.has_non_finite = true;
            return;
        }
        if val < stats.min {
            stats.min = val;
        }
        if val > stats.max {
            stats.max = val;
        }
        if val > 0.0 && val < stats.min_positive {
            stats.min_positive = val;
        }
    });

    stats
}

/// Executes `f(i)` for `i in 0..len` in parallel on Lace's work-stealing worker pool.
///
/// `f` must not call Sylvan allocating operations (read-only DD lookups and pure
/// Rust computation such as LP solving are safe). Any Rust panic inside `f` is
/// caught before crossing the C boundary and re-raised on the calling thread.
pub fn lace_parallel_for<F>(len: usize, grain: usize, f: F)
where
    F: Fn(usize) + Sync,
{
    if len == 0 {
        return;
    }
    let grain = grain.max(1);
    if len <= grain {
        for i in 0..len {
            f(i);
        }
        return;
    }

    struct ParForCtx<'a, F: Fn(usize) + Sync> {
        f: &'a F,
        panic_payload: Mutex<Option<Box<dyn Any + Send>>>,
        panicked: AtomicBool,
    }

    extern "C" fn trampoline<F: Fn(usize) + Sync>(index: usize, ctx: *const c_void) {
        let ctx = unsafe { &*(ctx as *const ParForCtx<'_, F>) };
        if ctx.panicked.load(Ordering::Relaxed) {
            return;
        }
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (ctx.f)(index);
        })) {
            ctx.panicked.store(true, Ordering::Relaxed);
            let mut slot = ctx.panic_payload.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Some(payload);
            }
        }
    }

    let ctx = ParForCtx {
        f: &f,
        panic_payload: Mutex::new(None),
        panicked: AtomicBool::new(false),
    };
    unsafe {
        Lace_parallel_for(
            0,
            len,
            grain,
            trampoline::<F>,
            (&ctx as *const ParForCtx<'_, F>) as *const c_void,
        );
    }
    if let Some(payload) = ctx
        .panic_payload
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
    {
        std::panic::resume_unwind(payload);
    }
}

/// Finds all unique sub-ADD roots whose top variable index is `>= first_act_var`.
///
/// Requires state variables to be ordered strictly above action variables
/// (`state_var < first_act_var`).
pub fn add_find_action_roots(root: AddNode, first_act_var: BDDVAR) -> Vec<AddNode> {
    let mut visited: HashSet<MTBDD> = HashSet::new();
    let mut roots: Vec<AddNode> = Vec::new();
    let mut stack = vec![regular_node(root.0)];

    while let Some(node) = stack.pop() {
        if is_constant(node) || !visited.insert(node) {
            continue;
        }
        let var = read_var_index(node);
        if var >= first_act_var {
            roots.push(AddNode(node));
        } else {
            stack.push(regular_node(read_then(node)));
            stack.push(regular_node(read_else(node)));
        }
    }

    roots
}

/// Extracts all non-sentinel `(action_bitmask, payoff)` entries from an action sub-ADD.
///
/// `all_act_vars` must be sorted in strictly increasing DD variable order, and
/// `act_root` may only reference variables in `all_act_vars`. Bit `n - 1 - pos`
/// of the returned `u128` mask corresponds to `all_act_vars[pos]`.
///
/// Performs only read-only Sylvan unique-table lookups (no allocations or GC),
/// so it is safe to call concurrently from Lace worker threads.
pub fn add_extract_action_entries(
    act_root: AddNode,
    all_act_vars: &[BDDVAR],
    sentinel: AddNode,
    out: &mut Vec<(u128, f64)>,
) {
    let num_vars = all_act_vars.len();
    assert!(
        num_vars <= 128,
        "CSG hybrid solver supports at most 128 action DD variables (got {num_vars})"
    );
    out.clear();

    fn rec(
        node: MTBDD,
        all_act_vars: &[BDDVAR],
        num_vars: usize,
        var_pos: usize,
        mask: u128,
        sentinel: MTBDD,
        out: &mut Vec<(u128, f64)>,
    ) {
        if node == sentinel {
            return;
        }
        if var_pos == num_vars {
            debug_assert!(is_constant(node));
            out.push((mask, leaf_to_f64(node)));
            return;
        }
        let bit = 1u128 << (num_vars - 1 - var_pos);
        if !is_constant(node) {
            let node_var = read_var_index(node);
            debug_assert!(
                node_var >= all_act_vars[var_pos],
                "action sub-ADD variable {node_var} out of order relative to {}",
                all_act_vars[var_pos]
            );
            if node_var == all_act_vars[var_pos] {
                rec(
                    regular_node(read_else(node)),
                    all_act_vars,
                    num_vars,
                    var_pos + 1,
                    mask,
                    sentinel,
                    out,
                );
                rec(
                    regular_node(read_then(node)),
                    all_act_vars,
                    num_vars,
                    var_pos + 1,
                    mask | bit,
                    sentinel,
                    out,
                );
                return;
            }
        }
        // Skipped action variable: fork into both 0 and 1 assignments.
        rec(
            node,
            all_act_vars,
            num_vars,
            var_pos + 1,
            mask,
            sentinel,
            out,
        );
        rec(
            node,
            all_act_vars,
            num_vars,
            var_pos + 1,
            mask | bit,
            sentinel,
            out,
        );
    }

    rec(
        regular_node(act_root.0),
        all_act_vars,
        num_vars,
        0,
        0,
        sentinel.0,
        out,
    );
}

/// Replaces action-subtree roots (`var >= first_act_var`) in `root` with their
/// scalar values from `replacements`, turning `sentinel` leaves into `0.0`.
///
/// Runs fully in parallel on Lace via `Sylvan_mtbdd_uapply`, using a monotonic
/// 64-bit epoch so Sylvan's lock-free operation cache never collides across calls.
pub fn add_substitute_subtrees(
    root: AddNode,
    replacements: &HashMap<AddNode, f64>,
    first_act_var: BDDVAR,
    sentinel: AddNode,
) -> AddNode {
    let ctx = SubstituteCtx {
        sentinel: sentinel.0,
        first_act_var,
        replacements: replacements as *const HashMap<AddNode, f64>,
    };
    let epoch = SUBSTITUTE_EPOCH.fetch_add(1, Ordering::Relaxed);
    SUBSTITUTE_CTX.store(
        &ctx as *const SubstituteCtx as *mut SubstituteCtx,
        Ordering::Release,
    );
    let _guard = ResetSubstituteCtxGuard;

    let op: MTBDD_UAPPLY_OP = mtbdd_substitute_uop;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_uapply(root.0, op, epoch) },
        "Sylvan_mtbdd_uapply(substitute_subtrees)",
    ))
}

/// ADD if-then-else with a BDD condition.
pub fn add_ite(cond: BddNode, then_branch: AddNode, else_branch: AddNode) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_ite(cond.0, then_branch.0, else_branch.0) },
        "Sylvan_mtbdd_ite",
    ))
}

/// Sum-abstracts `vars` from `f`.
pub fn add_sum_abstract(f: AddNode, vars: VarSet) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_abstract_plus(f.0, vars.0) },
        "Sylvan_mtbdd_abstract_plus",
    ))
}

/// OR-style abstraction alias for 0-1 ADDs.
///
/// Implemented as max-abstraction.
pub fn add_or_abstract(f: AddNode, vars: VarSet) -> AddNode {
    add_max_abstract(f, vars)
}

/// Max-abstracts `vars` from `f`.
pub fn add_max_abstract(f: AddNode, vars: VarSet) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_abstract_max(f.0, vars.0) },
        "Sylvan_mtbdd_abstract_max",
    ))
}

/// Min-abstracts `vars` from `f`.
pub fn add_min_abstract(f: AddNode, vars: VarSet) -> AddNode {
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_abstract_min(f.0, vars.0) },
        "Sylvan_mtbdd_abstract_min",
    ))
}

/// Converts an ADD into a 0-1 BDD using strict threshold `EPS`.
pub fn add_to_bdd(a: AddNode) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_mtbdd_strict_threshold_double(a.0, EPS) },
        "Sylvan_mtbdd_strict_threshold_double",
    ))
}

/// Converts an ADD into a 0-1 BDD using strict threshold `0.0` (`a > 0.0`).
pub fn add_strictly_positive(a: AddNode) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_mtbdd_strict_threshold_double(a.0, 0.0) },
        "Sylvan_mtbdd_strict_threshold_double(> 0.0)",
    ))
}

/// Converts a BDD to a 0-1 ADD (`true -> 1`, `false -> 0`).
pub fn bdd_to_add(b: BddNode) -> AddNode {
    protected_add!(one, add_const(1.0));
    protected_add!(zero, add_const(0.0));
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_ite(b.0, one.get().0, zero.get().0) },
        "Sylvan_mtbdd_ite(bdd_to_add)",
    ))
}

/// Returns the BDD for pointwise comparison `a > b`.
pub fn add_greater_than(a: AddNode, b: AddNode) -> BddNode {
    protected_add!(diff, add_minus(a, b));
    add_to_bdd(diff.get())
}

/// Returns the BDD for pointwise comparison `a < b`.
pub fn add_less_than(a: AddNode, b: AddNode) -> BddNode {
    protected_add!(diff, add_minus(b, a));
    add_to_bdd(diff.get())
}

/// Returns the BDD for pointwise comparison `a >= b`.
pub fn add_greater_or_equal(a: AddNode, b: AddNode) -> BddNode {
    protected_bdd!(lt, add_less_than(a, b));
    bdd_not(lt.get())
}

/// Returns the BDD for pointwise comparison `a <= b`.
pub fn add_less_or_equal(a: AddNode, b: AddNode) -> BddNode {
    protected_bdd!(gt, add_greater_than(a, b));
    bdd_not(gt.get())
}

/// Returns the BDD for pointwise comparison `a == b`.
pub fn add_equals(a: AddNode, b: AddNode) -> BddNode {
    protected_bdd!(gt, add_greater_than(a, b));
    protected_bdd!(lt, add_less_than(a, b));
    protected_bdd!(neq, bdd_or(gt.get(), lt.get()));
    bdd_not(neq.get())
}

/// Returns the BDD for pointwise comparison `a != b`.
pub fn add_nequals(a: AddNode, b: AddNode) -> BddNode {
    protected_bdd!(gt, add_greater_than(a, b));
    protected_bdd!(lt, add_less_than(a, b));
    bdd_or(gt.get(), lt.get())
}

/// Minimises the size of f, ensuring to preseve values within the care set c
pub fn bdd_restrict(f: BddNode, c: BddNode) -> BddNode {
    BddNode(must_node(
        unsafe { Sylvan_restrict(f.0, c.0) },
        "Sylvan_restrict",
    ))
}

/// Minimises the size of f, ensuring to preserve values within the care set c.
pub fn add_restrict(f: AddNode, c: BddNode) -> AddNode {
    let op: MTBDD_APPLY_OP = mtbdd_restrict_op;
    AddNode(must_node(
        unsafe { Sylvan_mtbdd_apply(f.0, c.0, op) },
        "Sylvan_mtbdd_apply(restrict)",
    ))
}

/// Zeroes out `f` on all assignments where `mask` is false (`ite(mask, f, 0.0)`).
pub fn add_mask(f: AddNode, mask: BddNode) -> AddNode {
    protected_add!(zero, add_const(0.0));
    add_ite(mask, f, zero.get())
}

/// Sup-norm equality check with tolerance.
pub fn add_equal_sup_norm(a: AddNode, b: AddNode, tolerance: f64) -> bool {
    unsafe { Sylvan_mtbdd_equal_norm_d(a.0, b.0, tolerance) == SYLVAN_TRUE }
}

/// Returns the global numeric tolerance used by DD helpers.
pub fn epsilon() -> f64 {
    EPS
}

/// Counts satisfying minterms for a relation over `num_vars` variables.
pub fn bdd_count_minterms(rel: BddNode, num_vars: u32) -> u64 {
    unsafe { Sylvan_mtbdd_satcount(rel.0, num_vars as usize) }.round() as u64
}

/// Returns the number of DAG nodes reachable from `root`.
pub fn dag_size(root: MTBDD) -> usize {
    unsafe { Sylvan_mtbdd_nodecount(regular_node(root)) as usize }
}

/// Traverses each unique reachable node from `root` once.
pub fn foreach_node<F: FnMut(MTBDD)>(root: MTBDD, mut f: F) {
    let mut visited: HashSet<MTBDD> = HashSet::new();
    let mut stack = vec![regular_node(root)];

    while let Some(node) = stack.pop() {
        let node = regular_node(node);
        if !visited.insert(node) {
            continue;
        }
        f(node);
        if !is_constant(node) {
            stack.push(read_then(node));
            stack.push(read_else(node));
        }
    }
}

/// Returns the sorted, deduplicated floating-point terminal leaf values of `root`.
pub fn terminal_values(root: AddNode) -> Vec<f64> {
    let mut out = Vec::new();
    foreach_node(root.0, |n| {
        if is_constant(n) {
            out.push(leaf_to_f64(n));
        }
    });
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out.dedup();
    out
}

/// Returns unique terminal nodes reachable from `root`.
pub fn terminal_nodes(root: AddNode) -> Vec<MTBDD> {
    let mut out = Vec::new();
    foreach_node(root.0, |n| {
        if is_constant(n) {
            out.push(regular_node(n));
        }
    });
    out.sort_unstable();
    out.dedup();
    out
}

/// Returns the number of unique terminal nodes under `root`.
pub fn num_terminals(root: AddNode) -> usize {
    terminal_nodes(root).len()
}

/// Returns the number of unique nodes under `node`.
pub fn num_nodes(node: MTBDD) -> usize {
    dag_size(node)
}

/// Computes standard statistics for an ADD root.
pub fn add_stats(root: AddNode, num_vars: u32) -> AddStats {
    let minterms =
        unsafe { sylvan_sys_prismulti::mtbdd::Sylvan_mtbdd_satcount(root.0, num_vars as usize) }
            .round() as u64;
    AddStats {
        node_count: dag_size(root.0),
        terminal_count: num_terminals(root),
        minterms,
    }
}

fn var_index_label_map(var_names: &HashMap<BDD, String>) -> HashMap<BDDVAR, String> {
    let mut labels = HashMap::new();
    for (&node, name) in var_names {
        let var_index = read_var_index(node);
        if var_index != BDDVAR::MAX {
            labels.entry(var_index).or_insert_with(|| name.clone());
        }
    }
    labels
}

fn dump_add_dot_rec<W: Write>(
    n: MTBDD,
    out: &mut W,
    labels: &HashMap<BDDVAR, String>,
    ids: &mut HashMap<MTBDD, usize>,
    next_id: &mut usize,
    visited: &mut HashSet<MTBDD>,
) -> io::Result<()> {
    let n = regular_node(n);
    if !visited.insert(n) {
        return Ok(());
    }

    let this = intern_id(ids, next_id, n);
    let var = read_var_index(n);
    if var == BDDVAR::MAX {
        let v = add_value(n).unwrap_or(f64::NAN);
        writeln!(out, "  n{} [shape=box,label=\"{}\"] ;", this, v)?;
        return Ok(());
    }

    let t = regular_node(read_then(n));
    let e = regular_node(read_else(n));
    let tid = intern_id(ids, next_id, t);
    let eid = intern_id(ids, next_id, e);
    let label = var_label(var, labels);

    writeln!(out, "  n{} [shape=ellipse,label=\"{}\"] ;", this, label)?;
    writeln!(out, "  n{} -> n{};", this, tid)?;
    writeln!(out, "  n{} -> n{} [style=dashed];", this, eid)?;

    dump_add_dot_rec(t, out, labels, ids, next_id, visited)?;
    dump_add_dot_rec(e, out, labels, ids, next_id, visited)?;
    Ok(())
}

/// Writes a Graphviz DOT dump of an ADD.
pub fn dump_add_dot(root: AddNode, path: &str, var_names: &HashMap<BDD, String>) -> io::Result<()> {
    let mut out = File::create(path)?;
    writeln!(out, "digraph ADD {{")?;
    writeln!(out, "  rankdir=TB;")?;

    let mut ids: HashMap<MTBDD, usize> = HashMap::new();
    let mut next_id = 0usize;
    let mut visited: HashSet<MTBDD> = HashSet::new();
    let labels = var_index_label_map(var_names);

    let root_reg = regular_node(root.0);
    dump_add_dot_rec(
        root_reg,
        &mut out,
        &labels,
        &mut ids,
        &mut next_id,
        &mut visited,
    )?;
    writeln!(out, "}}")?;
    Ok(())
}

/// Writes a Graphviz DOT dump of a BDD.
pub fn dump_bdd_dot(root: BddNode, path: &str, var_names: &HashMap<BDD, String>) -> io::Result<()> {
    dump_add_dot(AddNode(root.0), path, var_names)
}

/// Builds the BDD cube matching `vars` (LSB..MSB) to binary `index`.
///
/// Returns `bdd_one()` when `vars` is empty (requiring `index == 0`).
pub fn encode_index_bdd(mgr: &DDManager, vars: &[BDDVAR], index: usize) -> BddNode {
    debug_assert!(
        vars.len() >= usize::BITS as usize || index < (1usize << vars.len()),
        "index {index} does not fit in {} bits",
        vars.len()
    );

    protected_bdd!(cube, bdd_one());
    protected_bdd!(var_node);
    protected_bdd!(lit);
    for (bit, &var_idx) in vars.iter().enumerate() {
        var_node.replace(bdd_var(mgr, var_idx));
        if (index & (1usize << bit)) != 0 {
            lit.replace(var_node.get());
        } else {
            lit.replace(bdd_not(var_node.get()));
        }
        cube.set(bdd_and(cube.get(), lit.get()));
    }
    cube.get()
}

/// Builds the all-zero BDD cube over `vars`.
///
/// Returns `bdd_one()` when `vars` is empty.
pub fn encode_zero_bdd(mgr: &DDManager, vars: &[BDDVAR]) -> BddNode {
    encode_index_bdd(mgr, vars, 0)
}

/// Builds the BDD encoding unsigned `vars <= bound` (little-endian: `vars[0]` is LSB).
///
/// Runs in `O(n)` BDD operations without materializing an `O(2^n)`-leaf ADD.
pub fn encode_le_bdd(mgr: &DDManager, vars: &[BDDVAR], bound: i64) -> BddNode {
    if bound < 0 {
        return bdd_zero();
    }
    let n = vars.len();
    if n == 0 {
        return bdd_one();
    }
    if n < 63 && bound >= (1i64 << n) - 1 {
        return bdd_one();
    }

    let c = bound as u64;
    protected_bdd!(le, bdd_one());
    protected_bdd!(v);
    protected_bdd!(not_v);

    for (bit, &var_idx) in vars.iter().enumerate() {
        v.replace(bdd_var(mgr, var_idx));
        not_v.replace(bdd_not(v.get()));
        if ((c >> bit) & 1) != 0 {
            // c_bit == 1: v == 0 guarantees `< c`; v == 1 defers to lower bits.
            le.set(bdd_or(not_v.get(), le.get()));
        } else {
            // c_bit == 0: v == 1 guarantees `> c`; v == 0 defers to lower bits.
            le.set(bdd_and(not_v.get(), le.get()));
        }
    }

    le.get()
}

/// Builds the BDD encoding unsigned `next == curr + delta` without wraparound
/// (`0 <= curr + delta < 2^n`), where `curr_vars` and `next_vars` are little-endian
/// (`vars[0]` is LSB).
///
/// Runs in `O(n)` BDD operations (~45 nodes for a 16-bit counter) instead of
/// materializing `O(2^n)`-leaf ADDs.
pub fn encode_add_const_bdd(
    mgr: &DDManager,
    curr_vars: &[BDDVAR],
    next_vars: &[BDDVAR],
    delta: i64,
) -> BddNode {
    assert_eq!(
        curr_vars.len(),
        next_vars.len(),
        "curr and next bit-vectors must have equal width"
    );
    if delta < 0 {
        // `next == curr - |delta|` is equivalent to `curr == next + |delta|`.
        let Some(pos) = delta.checked_neg() else {
            return bdd_zero();
        };
        return encode_add_const_bdd(mgr, next_vars, curr_vars, pos);
    }

    let n = curr_vars.len();
    let d = delta as u64;
    if n == 0 {
        return if d == 0 { bdd_one() } else { bdd_zero() };
    }
    if n < 64 && d >= (1u64 << n) {
        return bdd_zero();
    }

    // Build MSB -> LSB so higher-level variables are combined above lower-level suffixes.
    // `eq_c0`: bits `[bit..n]` match with carry-in 0 and carry-out 0 (no overflow).
    // `eq_c1`: bits `[bit..n]` match with carry-in 1 and carry-out 0 (no overflow).
    protected_bdd!(eq_c0, bdd_one());
    protected_bdd!(eq_c1, bdd_zero());
    protected_bdd!(ci);
    protected_bdd!(ni);
    protected_bdd!(not_ci);
    protected_bdd!(not_ni);
    protected_bdd!(same);
    protected_bdd!(c0_n1);
    protected_bdd!(c1_n0);
    protected_bdd!(branch0);
    protected_bdd!(branch1);
    protected_bdd!(mixed);
    protected_bdd!(next_c0);
    protected_bdd!(next_c1);

    for bit in (0..n).rev() {
        ci.replace(bdd_var(mgr, curr_vars[bit]));
        ni.replace(bdd_var(mgr, next_vars[bit]));
        not_ci.replace(bdd_not(ci.get()));
        not_ni.replace(bdd_not(ni.get()));
        same.replace(bdd_equals(ci.get(), ni.get()));
        c0_n1.replace(bdd_and(not_ci.get(), ni.get()));
        c1_n0.replace(bdd_and(ci.get(), not_ni.get()));

        // `(!ci & ni & eq_c0) | (ci & !ni & eq_c1)` appears in both d_bit == 0 (cin=1)
        // and d_bit == 1 (cin=0).
        branch0.replace(bdd_and(c0_n1.get(), eq_c0.get()));
        branch1.replace(bdd_and(c1_n0.get(), eq_c1.get()));
        mixed.replace(bdd_or(branch0.get(), branch1.get()));

        if ((d >> bit) & 1) == 0 {
            next_c0.replace(bdd_and(same.get(), eq_c0.get()));
            next_c1.replace(mixed.get());
        } else {
            next_c0.replace(mixed.get());
            next_c1.replace(bdd_and(same.get(), eq_c1.get()));
        }
        eq_c0.replace(next_c0.get());
        eq_c1.replace(next_c1.get());
    }

    eq_c0.get()
}

/// Builds an ADD that decodes a bit-vector assignment into its integer value.
///
/// Bit order is little-endian with respect to `indices` (`indices[0]` is LSB).
pub fn get_encoding(mgr: &mut DDManager, indices: &[BDDVAR]) -> AddNode {
    protected_add!(result, add_const(0.0));
    protected_add!(var_add);
    protected_add!(weight);
    protected_add!(weighted);

    for (i, &var) in indices.iter().enumerate() {
        var_add.replace(add_var(mgr, var));
        weight.replace(add_const((1u64 << i) as f64));
        weighted.replace(add_times(var_add.get(), weight.get()));
        result.set(add_plus(result.get(), weighted.get()));
    }

    result.get()
}

/// Normalizes `m` over `vars` by dividing by the local sum.
///
/// Zero denominators are replaced with `1` to avoid division by zero.
pub fn unif(m: AddNode, vars: VarSet) -> AddNode {
    protected_add!(denom, add_sum_abstract(m, vars));
    protected_bdd!(denom_bdd, add_to_bdd(denom.get()));
    protected_add!(one, add_const(1.0));
    protected_add!(denom_safe, add_ite(denom_bdd.get(), denom.get(), one.get()));
    add_divide(m, denom_safe.get())
}
