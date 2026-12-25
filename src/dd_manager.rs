//! Runtime ownership/types for Sylvan-backed DD operations.

pub mod dd;
pub mod protected_local;
pub mod protected_slot;

use std::{
    env,
    sync::{Mutex, MutexGuard, OnceLock},
};

use sylvan_sys_prismulti::{
    BDD, BDDMAP, BDDSET, BDDVAR as SYLVAN_BDDVAR, MTBDD,
    bdd::{Sylvan_get_granularity, Sylvan_set_granularity},
    common::{Sylvan_init_package, Sylvan_set_limits},
    lace::Lace_start,
    mt::Sylvan_init_mt,
    mtbdd::{Sylvan_init_bdd, Sylvan_init_mtbdd},
};

/// Default sup-norm numerical convergence tolerance (`1e-10`).
pub const EPS: f64 = 1e-10;

/// Structural statistics for an ADD transition diagram.
#[derive(Debug, Clone, Copy)]
pub struct AddStats {
    /// Number of unique internal + terminal DAG nodes.
    pub node_count: usize,
    /// Number of distinct terminal leaf values.
    pub terminal_count: usize,
    /// Number of non-zero minterms over the diagram's variable domain.
    pub minterms: u64,
}

/// Typed wrapper for a Sylvan boolean decision diagram (BDD) node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BddNode(pub BDD);

/// Typed wrapper for a Sylvan variable-substitution map (`BDDMAP`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BddMap(pub BDDMAP);

/// Typed wrapper for a Sylvan variable cube / set (`BDDSET`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VarSet(pub BDDSET);

/// Decision-diagram variable index type.
pub type BDDVAR = SYLVAN_BDDVAR;

/// Typed wrapper for a Sylvan algebraic decision diagram / MTBDD node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AddNode(pub MTBDD);

impl BddNode {
    /// Returns the regular (non-complemented) node representation.
    #[inline]
    pub fn regular(self) -> Self {
        if self.is_complemented() {
            Self(unsafe { sylvan_sys_prismulti::mtbdd::Sylvan_mtbdd_comp(self.0) })
        } else {
            self
        }
    }

    /// Returns whether this node is represented as complemented.
    #[inline]
    pub fn is_complemented(self) -> bool {
        unsafe { sylvan_sys_prismulti::mtbdd::Sylvan_mtbdd_hascomp(self.0) != 0 }
    }
}

#[derive(Default)]
struct SylvanRuntime {
    initialized: bool,
}

/// Owner of DD variable allocation and the process-wide Sylvan runtime lock.
pub struct DDManager {
    pub(crate) next_var_index: BDDVAR,
    #[allow(dead_code)]
    runtime_guard: Option<MutexGuard<'static, ()>>,
}

fn env_u32(name: &str) -> Option<u32> {
    env::var(name).ok().and_then(|raw| raw.parse::<u32>().ok())
}

fn sylvan_api_mutex() -> &'static Mutex<()> {
    static API_MUTEX: OnceLock<Mutex<()>> = OnceLock::new();
    API_MUTEX.get_or_init(|| Mutex::new(()))
}

fn lock_sylvan_api() -> MutexGuard<'static, ()> {
    sylvan_api_mutex()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn sylvan_runtime() -> &'static Mutex<SylvanRuntime> {
    static RUNTIME: OnceLock<Mutex<SylvanRuntime>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(SylvanRuntime::default()))
}

fn lock_runtime() -> std::sync::MutexGuard<'static, SylvanRuntime> {
    sylvan_runtime()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn ensure_runtime_started() {
    let mut runtime = lock_runtime();
    if !runtime.initialized {
        let workers = env_u32("PRISM_SYLVAN_WORKERS").unwrap_or(0);
        let memory_cap = env::var("PRISM_SYLVAN_MEMORY_CAP")
            .ok()
            .and_then(|raw| raw.parse::<usize>().ok())
            .unwrap_or(1usize << 30);
        let table_ratio = env::var("PRISM_SYLVAN_TABLE_RATIO")
            .ok()
            .and_then(|raw| raw.parse::<i32>().ok())
            .unwrap_or(1);
        let initial_ratio = env::var("PRISM_SYLVAN_INITIAL_RATIO")
            .ok()
            .and_then(|raw| raw.parse::<i32>().ok())
            .unwrap_or(5);
        unsafe {
            Lace_start(workers, 0);
            Sylvan_set_limits(memory_cap, table_ratio, initial_ratio);
            Sylvan_init_package();
            Sylvan_init_mt();
            Sylvan_init_mtbdd();
            Sylvan_init_bdd();
            if let Some(granularity) = env_u32("PRISM_SYLVAN_GRANULARITY")
                && granularity > 0
            {
                Sylvan_set_granularity(granularity as i32);
            }
            let _ = Sylvan_get_granularity();
        }
        runtime.initialized = true;
    }
}

impl DDManager {
    /// Creates a DD manager and initializes the global Sylvan runtime if needed.
    pub fn new() -> Self {
        let runtime_guard = lock_sylvan_api();
        ensure_runtime_started();
        Self {
            next_var_index: 0,
            runtime_guard: Some(runtime_guard),
        }
    }

    /// Allocates and returns a fresh DD variable index.
    pub fn new_var(&mut self) -> BDDVAR {
        let idx = self.next_var_index;
        self.next_var_index += 1;
        idx
    }

    /// Returns the number of allocated DD variables.
    pub fn var_count(&self) -> usize {
        self.next_var_index as usize
    }
}

impl Default for DDManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{BddNode, DDManager};
    use crate::{dd_manager::dd, protected_add, protected_bdd};

    fn assert_witness_satisfies(root: BddNode, mgr: &mut DDManager, witness: &[i32]) {
        protected_add!(root_add, dd::bdd_to_add(root));
        let value = dd::add_eval_value(mgr, root_add.get(), witness);
        assert_eq!(value, 1.0, "extracted witness must satisfy root BDD");
    }

    #[test]
    fn extract_leftmost_path_handles_non_complemented_root() {
        let mut mgr = DDManager::new();

        let x0_idx = mgr.new_var();
        protected_bdd!(x0, dd::bdd_var(&mgr, x0_idx));
        assert!(!x0.get().is_complemented());

        let witness =
            dd::extract_leftmost_path_from_bdd(&mgr, x0.get()).expect("x0 should be satisfiable");

        assert_eq!(witness[0], 1, "leftmost witness for x0 must set x0=1");
        assert_witness_satisfies(x0.get(), &mut mgr, &witness);
    }

    #[test]
    fn extract_leftmost_path_handles_complemented_root() {
        let mut mgr = DDManager::new();

        let x0_idx = mgr.new_var();
        protected_bdd!(x0, dd::bdd_var(&mgr, x0_idx));
        protected_bdd!(not_x0, dd::bdd_not(x0.get()));
        assert!(not_x0.get().is_complemented());

        let witness = dd::extract_leftmost_path_from_bdd(&mgr, not_x0.get())
            .expect("!x0 should be satisfiable");

        assert_eq!(witness[0], 0, "leftmost witness for !x0 must set x0=0");
        assert_witness_satisfies(not_x0.get(), &mut mgr, &witness);
    }

    #[test]
    fn add_max_abstract_takes_max_over_abstracted_var() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();

        protected_bdd!(cond, dd::bdd_var(&mgr, x0));
        protected_add!(then_branch, dd::add_const(0.2));
        protected_add!(else_branch, dd::add_const(0.7));
        protected_add!(
            f,
            dd::add_ite(cond.get(), then_branch.get(), else_branch.get())
        );

        crate::protected_var_set!(vars, dd::var_set_from_indices(&[x0]));
        protected_add!(max_abs, dd::add_max_abstract(f.get(), vars.get()));

        let value = dd::add_value(max_abs.get().0)
            .expect("max abstraction over x0 should yield a constant");
        assert!(
            (value - 0.7).abs() < 1e-12,
            "expected max value 0.7, got {value}"
        );
    }

    #[test]
    fn add_min_abstract_takes_min_over_abstracted_var() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();

        protected_bdd!(cond, dd::bdd_var(&mgr, x0));
        protected_add!(then_branch, dd::add_const(0.2));
        protected_add!(else_branch, dd::add_const(0.7));
        protected_add!(
            f,
            dd::add_ite(cond.get(), then_branch.get(), else_branch.get())
        );

        crate::protected_var_set!(vars, dd::var_set_from_indices(&[x0]));
        protected_add!(min_abs, dd::add_min_abstract(f.get(), vars.get()));

        let value = dd::add_value(min_abs.get().0)
            .expect("min abstraction over x0 should yield a constant");
        assert!(
            (value - 0.2).abs() < 1e-12,
            "expected min value 0.2, got {value}"
        );
    }

    #[test]
    fn encode_index_bdd_empty_vars_returns_one() {
        let mgr = DDManager::new();
        protected_bdd!(cube, dd::encode_index_bdd(&mgr, &[], 0));
        assert_eq!(cube.get(), dd::bdd_one());
        protected_bdd!(zero_cube, dd::encode_zero_bdd(&mgr, &[]));
        assert_eq!(zero_cube.get(), dd::bdd_one());
    }

    #[test]
    fn encode_index_bdd_matches_expected_binary_assignment() {
        let mut mgr = DDManager::new();
        let v0 = mgr.new_var();
        let v1 = mgr.new_var();
        let v2 = mgr.new_var();

        // 5 in binary (LSB..MSB) is [1, 0, 1].
        protected_bdd!(cube, dd::encode_index_bdd(&mgr, &[v0, v1, v2], 5));
        assert_eq!(dd::bdd_count_minterms(cube.get(), 3), 1);

        let witness = dd::extract_leftmost_path_from_bdd(&mgr, cube.get())
            .expect("encoded index cube must be satisfiable");
        assert_eq!(witness, vec![1, 0, 1]);
    }

    #[test]
    fn bdd_exists_abstract_with_empty_var_set_is_identity() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        protected_bdd!(f, dd::bdd_var(&mgr, x0));
        crate::protected_var_set!(empty, dd::var_set_empty());
        protected_bdd!(res, dd::bdd_exists_abstract(f.get(), empty.get()));
        assert_eq!(res.get(), f.get());
    }

    #[test]
    fn add_max_and_min_abstract_with_empty_var_set_are_identity() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        protected_bdd!(cond, dd::bdd_var(&mgr, x0));
        protected_add!(then_branch, dd::add_const(0.2));
        protected_add!(else_branch, dd::add_const(0.7));
        protected_add!(
            f,
            dd::add_ite(cond.get(), then_branch.get(), else_branch.get())
        );

        crate::protected_var_set!(empty, dd::var_set_empty());
        protected_add!(max_res, dd::add_max_abstract(f.get(), empty.get()));
        protected_add!(min_res, dd::add_min_abstract(f.get(), empty.get()));
        assert_eq!(max_res.get(), f.get());
        assert_eq!(min_res.get(), f.get());
    }

    #[test]
    fn add_restrict_preserves_values_on_care_set_including_zero_leaf() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let x1 = mgr.new_var();
        let x2 = mgr.new_var();

        // Build f(x0, x1, x2) with 0.0, 0.25, and 0.75 leaves, independent of x0 on some paths
        // so add_restrict exercises vc < vf, vc == vf sibling-substitution, vf < vc, and 0.0 leaves.
        protected_bdd!(b0, dd::bdd_var(&mgr, x0));
        protected_bdd!(b1, dd::bdd_var(&mgr, x1));
        protected_bdd!(b2, dd::bdd_var(&mgr, x2));
        protected_bdd!(not_b0, dd::bdd_not(b0.get()));
        protected_bdd!(not_b1, dd::bdd_not(b1.get()));
        protected_bdd!(not_b2, dd::bdd_not(b2.get()));

        protected_add!(zero, dd::add_const(0.0));
        protected_add!(qtr, dd::add_const(0.25));
        protected_add!(three_qtr, dd::add_const(0.75));
        protected_add!(sub1, dd::add_ite(b2.get(), three_qtr.get(), zero.get()));
        protected_add!(f, dd::add_ite(b1.get(), sub1.get(), qtr.get()));

        // Pure 0.0 ADD restricted by a non-trivial care set must remain 0.0 everywhere.
        protected_add!(zero_restricted, dd::add_restrict(zero.get(), b0.get()));
        assert_eq!(dd::add_value(zero_restricted.get().0), Some(0.0));

        // Trivial care sets: true -> identity, false -> 0.0.
        protected_add!(r_true, dd::add_restrict(f.get(), dd::bdd_one()));
        assert_eq!(r_true.get(), f.get());
        protected_add!(r_false, dd::add_restrict(f.get(), dd::bdd_zero()));
        assert_eq!(dd::add_value(r_false.get().0), Some(0.0));

        // Care sets covering both regular and complemented BDD roots across all variable orderings.
        protected_bdd!(c_and, dd::bdd_and(b0.get(), b1.get()));
        protected_bdd!(c_comp, dd::bdd_not(c_and.get()));
        protected_bdd!(c_x0_or_x2, dd::bdd_or(b0.get(), not_b2.get()));
        protected_bdd!(c_not_x1, not_b1.get());
        let care_sets = [
            b0.get(),
            not_b0.get(),
            b1.get(),
            c_not_x1.get(),
            b2.get(),
            not_b2.get(),
            c_and.get(),
            c_comp.get(),
            c_x0_or_x2.get(),
        ];

        for care in care_sets {
            protected_add!(care_add, dd::bdd_to_add(care));
            protected_add!(restricted, dd::add_restrict(f.get(), care));

            // No node in the restricted ADD may have a BDD complement bit.
            dd::foreach_node(restricted.get().0, |n| {
                assert!(
                    !BddNode(n).is_complemented(),
                    "restricted ADD must not contain complemented nodes"
                );
            });

            // Every assignment inside `care` must agree exactly with `f`.
            for bits in 0..8_i32 {
                let inputs = [bits & 1, (bits >> 1) & 1, (bits >> 2) & 1];
                if dd::add_eval_value(&mgr, care_add.get(), &inputs) > 0.5 {
                    let expected = dd::add_eval_value(&mgr, f.get(), &inputs);
                    let actual = dd::add_eval_value(&mgr, restricted.get(), &inputs);
                    assert!(
                        (actual - expected).abs() < 1e-12,
                        "mismatch on inputs {:?}: expected {}, got {}",
                        inputs,
                        expected,
                        actual
                    );
                }
            }
        }
    }

    #[test]
    fn add_mask_zeros_outside_mask() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let x1 = mgr.new_var();

        protected_bdd!(b0, dd::bdd_var(&mgr, x0));
        protected_bdd!(b1, dd::bdd_var(&mgr, x1));
        protected_add!(v0, dd::add_const(0.3));
        protected_add!(v1, dd::add_const(0.8));
        protected_add!(f, dd::add_ite(b0.get(), v1.get(), v0.get()));
        protected_add!(masked, dd::add_mask(f.get(), b1.get()));

        assert!((dd::add_eval_value(&mgr, masked.get(), &[0, 0]) - 0.0).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, masked.get(), &[1, 0]) - 0.0).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, masked.get(), &[0, 1]) - 0.3).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, masked.get(), &[1, 1]) - 0.8).abs() < 1e-12);
    }

    #[test]
    fn build_swap_map_swaps_multi_var_pairs_bidirectionally() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let y0 = mgr.new_var();
        let x1 = mgr.new_var();
        let y1 = mgr.new_var();

        crate::protected_map!(swap_map, dd::build_swap_map(&mgr, &[x1, x0], &[y1, y0]));

        protected_bdd!(bx0, dd::bdd_var(&mgr, x0));
        protected_bdd!(bx1, dd::bdd_var(&mgr, x1));
        protected_bdd!(by0, dd::bdd_var(&mgr, y0));
        protected_bdd!(by1, dd::bdd_var(&mgr, y1));

        protected_bdd!(lhs, dd::bdd_and(bx0.get(), bx1.get()));
        protected_bdd!(expected, dd::bdd_and(by0.get(), by1.get()));
        protected_bdd!(swapped, dd::bdd_swap_variables(lhs.get(), swap_map.get()));
        assert_eq!(swapped.get(), expected.get());

        protected_bdd!(
            swapped_back,
            dd::bdd_swap_variables(swapped.get(), swap_map.get())
        );
        assert_eq!(swapped_back.get(), lhs.get());
    }

    #[test]
    fn var_set_from_indices_handles_unsorted_and_duplicate_vars() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let x1 = mgr.new_var();
        let x2 = mgr.new_var();

        crate::protected_var_set!(ordered, dd::var_set_from_indices(&[x0, x1, x2]));
        crate::protected_var_set!(
            unsorted_dups,
            dd::var_set_from_indices(&[x2, x0, x2, x1, x0])
        );
        assert_eq!(ordered.get(), unsorted_dups.get());

        protected_bdd!(b0, dd::bdd_var(&mgr, x0));
        protected_bdd!(b2, dd::bdd_var(&mgr, x2));
        protected_bdd!(conj, dd::bdd_and(b0.get(), b2.get()));
        protected_bdd!(
            exists_all,
            dd::bdd_exists_abstract(conj.get(), unsorted_dups.get())
        );
        assert_eq!(exists_all.get(), dd::bdd_one());
    }

    #[test]
    fn bdd_implies_and_forall_abstract_match_fused_variant() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let x1 = mgr.new_var();
        let x2 = mgr.new_var();

        protected_bdd!(b0, dd::bdd_var(&mgr, x0));
        protected_bdd!(b1, dd::bdd_var(&mgr, x1));
        protected_bdd!(b2, dd::bdd_var(&mgr, x2));
        protected_bdd!(a, dd::bdd_or(b0.get(), b1.get()));
        protected_bdd!(b, dd::bdd_and(b0.get(), b2.get()));

        crate::protected_var_set!(vars_12, dd::var_set_from_indices(&[x1, x2]));
        crate::protected_var_set!(empty, dd::var_set_empty());

        for vars in [vars_12.get(), empty.get()] {
            protected_bdd!(imp, dd::bdd_implies(a.get(), b.get()));
            protected_bdd!(unfused, dd::bdd_forall_abstract(imp.get(), vars));
            protected_bdd!(
                fused,
                dd::bdd_implies_then_forallabs(a.get(), b.get(), vars)
            );
            assert_eq!(unfused.get(), fused.get());
        }
    }

    #[test]
    fn add_builtins_and_zero_div_zero_and_inf_abstraction() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        protected_bdd!(b0, dd::bdd_var(&mgr, x0));

        // 0.0 / 0.0 == 0.0
        protected_add!(z, dd::add_const(0.0));
        protected_add!(q, dd::add_divide(z.get(), z.get()));
        assert_eq!(dd::add_value(q.get().0), Some(0.0));

        // min, max, pow, floor
        protected_add!(a, dd::add_const(2.7));
        protected_add!(b, dd::add_const(3.0));
        protected_add!(min_ab, dd::add_min(a.get(), b.get()));
        protected_add!(max_ab, dd::add_max(a.get(), b.get()));
        protected_add!(two, dd::add_const(2.0));
        protected_add!(pow_2_3, dd::add_pow(two.get(), b.get()));
        protected_add!(fl_a, dd::add_floor(a.get()));
        assert_eq!(dd::add_value(min_ab.get().0), Some(2.7));
        assert_eq!(dd::add_value(max_ab.get().0), Some(3.0));
        assert_eq!(dd::add_value(pow_2_3.get().0), Some(8.0));
        assert_eq!(dd::add_value(fl_a.get().0), Some(2.0));

        // ±inf sentinels with max/min abstraction alongside 0.0 and negative leaves
        protected_add!(neg_inf, dd::add_const(f64::NEG_INFINITY));
        protected_add!(pos_inf, dd::add_const(f64::INFINITY));
        protected_add!(neg_one, dd::add_const(-1.0));
        protected_add!(f_max, dd::add_ite(b0.get(), neg_one.get(), neg_inf.get()));
        protected_add!(f_min, dd::add_ite(b0.get(), z.get(), pos_inf.get()));

        crate::protected_var_set!(v0, dd::var_set_from_indices(&[x0]));
        protected_add!(res_max, dd::add_max_abstract(f_max.get(), v0.get()));
        protected_add!(res_min, dd::add_min_abstract(f_min.get(), v0.get()));
        assert_eq!(dd::add_value(res_max.get().0), Some(-1.0));
        assert_eq!(dd::add_value(res_min.get().0), Some(0.0));
    }

    #[test]
    fn lace_parallel_for_computes_deterministically() {
        let _mgr = DDManager::new();
        let n = 257usize;
        let out: Vec<std::sync::atomic::AtomicUsize> = (0..n)
            .map(|_| std::sync::atomic::AtomicUsize::new(0))
            .collect();
        dd::lace_parallel_for(n, 1, |i| {
            out[i].store(i * i + 7, std::sync::atomic::Ordering::Relaxed);
        });
        for (i, slot) in out.iter().enumerate() {
            assert_eq!(slot.load(std::sync::atomic::Ordering::Relaxed), i * i + 7);
        }
    }

    #[test]
    fn hybrid_val_action_root_extraction_and_parallel_substitution() {
        use std::collections::HashMap;

        let mut mgr = DDManager::new();
        // State variable s0 above action variables a0, a1.
        let s0 = mgr.new_var();
        let a0 = mgr.new_var();
        let a1 = mgr.new_var();

        protected_bdd!(bs0, dd::bdd_var(&mgr, s0));
        protected_bdd!(ba0, dd::bdd_var(&mgr, a0));
        protected_bdd!(ba1, dd::bdd_var(&mgr, a1));

        protected_add!(neg_inf, dd::add_const(f64::NEG_INFINITY));
        protected_add!(v02, dd::add_const(0.2));
        protected_add!(v08, dd::add_const(0.8));

        // State s0=1: sub-ADD depends on a0 only (a1 skipped -> both a1=0 and a1=1 valid!).
        // a0=0 -> 0.2, a0=1 -> 0.8 (if a1=1) else -inf.
        protected_add!(a0_high, dd::add_ite(ba1.get(), v08.get(), neg_inf.get()));
        protected_add!(sub_s1, dd::add_ite(ba0.get(), a0_high.get(), v02.get()));
        // State s0=0: sentinel (-inf) everywhere (irrelevant state -> must become 0.0).
        protected_add!(z_sent, dd::add_ite(bs0.get(), sub_s1.get(), neg_inf.get()));

        let roots = dd::add_find_action_roots(z_sent.get(), a0);
        assert_eq!(roots, vec![sub_s1.get()]);

        let mut entries = Vec::new();
        dd::add_extract_action_entries(roots[0], &[a0, a1], neg_inf.get(), &mut entries);
        // Expected masks (a0 is bit 1, a1 is bit 0):
        // (0, 0) -> 0b00 -> 0.2
        // (0, 1) -> 0b01 -> 0.2 (a1 skipped on a0=0 branch)
        // (1, 1) -> 0b11 -> 0.8 ((1, 0) pruned as -inf)
        assert_eq!(entries, vec![(0b00, 0.2), (0b01, 0.2), (0b11, 0.8)]);

        // Substitute first with 0.65, then again on the SAME AddNode with 0.42 to verify epoch isolation.
        let mut map1 = HashMap::new();
        map1.insert(roots[0], 0.65);
        protected_add!(
            res1,
            dd::add_substitute_subtrees(z_sent.get(), &map1, a0, neg_inf.get())
        );
        assert!((dd::add_eval_value(&mgr, res1.get(), &[0, 0, 0]) - 0.0).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, res1.get(), &[1, 0, 0]) - 0.65).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, res1.get(), &[1, 1, 1]) - 0.65).abs() < 1e-12);

        let mut map2 = HashMap::new();
        map2.insert(roots[0], 0.42);
        protected_add!(
            res2,
            dd::add_substitute_subtrees(z_sent.get(), &map2, a0, neg_inf.get())
        );
        assert!((dd::add_eval_value(&mgr, res2.get(), &[0, 0, 0]) - 0.0).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, res2.get(), &[1, 0, 0]) - 0.42).abs() < 1e-12);
    }

    #[test]
    fn add_leaf_stats_mod_and_infinity_mvmult_semantics() {
        let mut mgr = DDManager::new();
        let x0 = mgr.new_var();
        let x1 = mgr.new_var();
        protected_bdd!(bx0, dd::bdd_var(&mgr, x0));
        protected_bdd!(bx1, dd::bdd_var(&mgr, x1));

        // 1. add_leaf_stats on finite mixed negative/zero/positive ADD.
        protected_add!(neg2, dd::add_const(-2.5));
        protected_add!(zero, dd::add_const(0.0));
        protected_add!(half, dd::add_const(0.5));
        protected_add!(ten, dd::add_const(10.0));
        protected_add!(lo, dd::add_ite(bx1.get(), half.get(), neg2.get()));
        protected_add!(hi, dd::add_ite(bx1.get(), ten.get(), zero.get()));
        protected_add!(mixed, dd::add_ite(bx0.get(), hi.get(), lo.get()));

        let stats = dd::add_leaf_stats(mixed.get());
        assert!(!stats.has_non_finite);
        assert!((stats.min - (-2.5)).abs() < 1e-12);
        assert!((stats.max - 10.0).abs() < 1e-12);
        assert!((stats.min_positive - 0.5).abs() < 1e-12);

        // With +inf leaf, has_non_finite becomes true while finite min/max/min_positive remain tracked.
        protected_add!(pos_inf, dd::add_const(f64::INFINITY));
        protected_add!(with_inf, dd::add_ite(bx0.get(), pos_inf.get(), lo.get()));
        let inf_stats = dd::add_leaf_stats(with_inf.get());
        assert!(inf_stats.has_non_finite);
        assert!((inf_stats.min - (-2.5)).abs() < 1e-12);
        assert!((inf_stats.max - 0.5).abs() < 1e-12);

        // 2. add_equal_sup_norm handles matching and mismatching +inf leaves.
        assert!(dd::add_equal_sup_norm(
            with_inf.get(),
            with_inf.get(),
            dd::epsilon()
        ));
        assert!(!dd::add_equal_sup_norm(
            with_inf.get(),
            mixed.get(),
            dd::epsilon()
        ));

        // 3. add_matrix_multiply with 0.0 * (+inf) == 0.0 and 0.5 * (+inf) == +inf.
        crate::protected_var_set!(x1_set, dd::var_set_from_indices(&[x1]));
        // Transition matrix T(x0, x1): for x0=0, (x1=0 -> 1.0, x1=1 -> 0.0); for x0=1, (x1=0 -> 0.5, x1=1 -> 0.5).
        protected_add!(one, dd::add_const(1.0));
        protected_add!(t_x0_0, dd::add_ite(bx1.get(), zero.get(), one.get()));
        protected_add!(t_x0_1, dd::add_const(0.5));
        protected_add!(t_mat, dd::add_ite(bx0.get(), t_x0_1.get(), t_x0_0.get()));
        // Target vector V(x1): x1=0 -> 3.0, x1=1 -> +inf.
        protected_add!(three, dd::add_const(3.0));
        protected_add!(v_vec, dd::add_ite(bx1.get(), pos_inf.get(), three.get()));
        protected_add!(
            mv,
            dd::add_matrix_multiply(t_mat.get(), v_vec.get(), x1_set.get())
        );
        assert!((dd::add_eval_value(&mgr, mv.get(), &[0, 0]) - 3.0).abs() < 1e-12);
        assert_eq!(dd::add_eval_value(&mgr, mv.get(), &[1, 0]), f64::INFINITY);

        // 4. add_mod including divisor 0.
        protected_add!(seven, dd::add_const(7.0));
        protected_add!(div3, dd::add_ite(bx0.get(), three.get(), zero.get()));
        protected_add!(modded, dd::add_mod(seven.get(), div3.get()));
        assert!((dd::add_eval_value(&mgr, modded.get(), &[0, 0]) - 0.0).abs() < 1e-12);
        assert!((dd::add_eval_value(&mgr, modded.get(), &[1, 0]) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn bitwise_encoding_le_and_add_const_match_exhaustive_semantics() {
        let mut mgr = DDManager::new();
        // 4-bit interleaved (curr, next) counter.
        let mut curr = Vec::new();
        let mut next = Vec::new();
        for _ in 0..4 {
            curr.push(mgr.new_var());
            next.push(mgr.new_var());
        }

        // 1. Verify O(n) `get_encoding` decodes all 16 values accurately.
        protected_add!(enc, dd::get_encoding(&mut mgr, &curr));
        let mut inputs = vec![0i32; mgr.var_count()];
        for u in 0usize..16 {
            for (bit, &v) in curr.iter().enumerate() {
                inputs[v as usize] = ((u >> bit) & 1) as i32;
            }
            assert!((dd::add_eval_value(&mgr, enc.get(), &inputs) - u as f64).abs() < 1e-12);
        }

        // 2. Verify `encode_le_bdd` across boundary & interior bounds.
        for bound in [-1i64, 0, 1, 4, 5, 10, 14, 15, 16] {
            protected_bdd!(le_bdd, dd::encode_le_bdd(&mgr, &curr, bound));
            protected_add!(le_add, dd::bdd_to_add(le_bdd.get()));
            for u in 0usize..16 {
                for (bit, &v) in curr.iter().enumerate() {
                    inputs[v as usize] = ((u >> bit) & 1) as i32;
                }
                let expected = if (u as i64) <= bound { 1.0 } else { 0.0 };
                assert_eq!(
                    dd::add_eval_value(&mgr, le_add.get(), &inputs),
                    expected,
                    "encode_le_bdd mismatch at u={u}, bound={bound}"
                );
            }
        }

        // 3. Verify `encode_add_const_bdd` exhaustively for positive, zero, and negative deltas.
        for delta in [-16i64, -5, -1, 0, 1, 3, 15, 16] {
            protected_bdd!(rel_bdd, dd::encode_add_const_bdd(&mgr, &curr, &next, delta));
            protected_add!(rel_add, dd::bdd_to_add(rel_bdd.get()));
            for u in 0usize..16 {
                for (bit, &v) in curr.iter().enumerate() {
                    inputs[v as usize] = ((u >> bit) & 1) as i32;
                }
                for w in 0usize..16 {
                    for (bit, &v) in next.iter().enumerate() {
                        inputs[v as usize] = ((w >> bit) & 1) as i32;
                    }
                    let expected = if (w as i64) == (u as i64) + delta {
                        1.0
                    } else {
                        0.0
                    };
                    assert_eq!(
                        dd::add_eval_value(&mgr, rel_add.get(), &inputs),
                        expected,
                        "encode_add_const_bdd mismatch at u={u}, w={w}, delta={delta}"
                    );
                }
            }
        }
    }
}
