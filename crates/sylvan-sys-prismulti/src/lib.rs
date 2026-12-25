//! Minimal unsafe Rust FFI bindings to Sylvan (v1.12.8) and Lace (v1.11.1) for `prismulti`.

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]

pub type MTBDD = u64;
pub type BDDVAR = u32;

pub type MTBDDMAP = MTBDD;
pub type BDD = MTBDD;
pub type BDDMAP = MTBDD;
pub type BDDSET = MTBDD;

pub const MTBDD_COMPLEMENT: MTBDD = 0x8000_0000_0000_0000;
pub const MTBDD_FALSE: MTBDD = 0;
pub const MTBDD_TRUE: MTBDD = 0x8000_0000_0000_0000;
pub const MTBDD_INVALID: MTBDD = 0xffff_ffff_ffff_ffff;

pub const SYLVAN_COMPLEMENT: MTBDD = MTBDD_COMPLEMENT;
pub const SYLVAN_FALSE: MTBDD = MTBDD_FALSE;
pub const SYLVAN_TRUE: MTBDD = MTBDD_TRUE;
pub const SYLVAN_INVALID: MTBDD = MTBDD_INVALID;

/// Lace work-stealing runtime bindings.
pub mod lace {
    use core::ffi::{c_int, c_uint, c_void};
    use core::marker::{PhantomData, PhantomPinned};

    pub type LACE_FOR_CB = extern "C" fn(usize, *const c_void);

    /// Opaque Lace worker handle passed to Lace callbacks.
    #[repr(C)]
    pub struct WorkerP {
        _data: [u8; 0],
        _marker: PhantomData<(*mut u8, PhantomPinned)>,
    }

    /// Opaque Lace task handle passed to Lace callbacks.
    #[repr(C)]
    pub struct Task {
        _data: [u8; 0],
        _marker: PhantomData<(*mut u8, PhantomPinned)>,
    }

    unsafe extern "C" {
        pub fn Lace_start(n_workers: c_uint, dqsize: usize);
        pub fn Lace_stop();
        pub fn Lace_workers() -> c_uint;
        pub fn Lace_is_worker() -> c_int;
        pub fn Lace_parallel_for(
            start: usize,
            end: usize,
            grain: usize,
            cb: LACE_FOR_CB,
            ctx: *const c_void,
        );
    }
}

/// Core Sylvan package configuration and GC bindings.
pub mod common {
    use core::ffi::c_int;

    unsafe extern "C" {
        pub fn Sylvan_set_limits(memory_cap: usize, table_ratio: c_int, initial_ratio: c_int);
        pub fn Sylvan_init_package();
        pub fn Sylvan_gc();
        pub fn Sylvan_clear_cache();
    }
}

/// Sylvan custom multi-terminal registry bindings.
pub mod mt {
    unsafe extern "C" {
        pub fn Sylvan_init_mt();
    }
}

/// Sylvan Boolean BDD bindings.
pub mod bdd {
    use core::ffi::c_int;

    use crate::{BDD, BDDMAP, BDDSET};

    unsafe extern "C" {
        pub fn Sylvan_set_granularity(granularity: c_int);
        pub fn Sylvan_get_granularity() -> c_int;
        pub fn Sylvan_not(a: BDD) -> BDD;
        pub fn Sylvan_and(a: BDD, b: BDD) -> BDD;
        pub fn Sylvan_or(a: BDD, b: BDD) -> BDD;
        pub fn Sylvan_xor(a: BDD, b: BDD) -> BDD;
        pub fn Sylvan_equiv(a: BDD, b: BDD) -> BDD;
        pub fn Sylvan_exists(a: BDD, vars: BDDSET) -> BDD;
        pub fn Sylvan_and_exists(a: BDD, b: BDD, vars: BDDSET) -> BDD;
        pub fn Sylvan_compose(f: BDD, m: BDDMAP) -> BDD;
        pub fn Sylvan_restrict(f: BDD, c: BDD) -> BDD;
    }
}

/// Sylvan MTBDD bindings.
pub mod mtbdd {
    use core::ffi::{c_double, c_int, c_long};

    use crate::lace::{Task, WorkerP};
    use crate::{BDDVAR, MTBDD, MTBDDMAP};

    pub type MTBDD_APPLY_OP =
        extern "C" fn(*mut WorkerP, *mut Task, *mut MTBDD, *mut MTBDD) -> MTBDD;
    pub type MTBDD_APPLYP_OP =
        extern "C" fn(*mut WorkerP, *mut Task, *mut MTBDD, *mut MTBDD, usize) -> MTBDD;
    pub type MTBDD_UAPPLY_OP = extern "C" fn(*mut WorkerP, *mut Task, MTBDD, usize) -> MTBDD;

    unsafe extern "C" {
        pub fn Sylvan_init_mtbdd();
        pub fn Sylvan_init_bdd();

        pub fn Sylvan_ithvar(var: BDDVAR) -> MTBDD;
        pub fn Sylvan_mtbdd_ithvar(var: BDDVAR) -> MTBDD;

        pub fn Sylvan_var(node: MTBDD) -> BDDVAR;
        pub fn Sylvan_low(node: MTBDD) -> MTBDD;
        pub fn Sylvan_high(node: MTBDD) -> MTBDD;

        pub fn Sylvan_mtbdd_isleaf(mtbdd: MTBDD) -> c_int;
        pub fn Sylvan_mtbdd_hascomp(dd: MTBDD) -> c_int;
        pub fn Sylvan_mtbdd_comp(dd: MTBDD) -> MTBDD;

        pub fn Sylvan_mtbdd_double(value: c_double) -> MTBDD;
        pub fn Sylvan_mtbdd_getdouble(terminal: MTBDD) -> c_double;

        pub fn Sylvan_mtbdd_plus(a: MTBDD, b: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_minus(a: MTBDD, b: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_times(a: MTBDD, b: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_min(a: MTBDD, b: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_max(a: MTBDD, b: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_ite(f: MTBDD, g: MTBDD, h: MTBDD) -> MTBDD;

        pub fn Sylvan_mtbdd_apply(a: MTBDD, b: MTBDD, op: MTBDD_APPLY_OP) -> MTBDD;
        pub fn Sylvan_mtbdd_applyp(
            a: MTBDD,
            b: MTBDD,
            p: usize,
            op: MTBDD_APPLYP_OP,
            opid: u64,
        ) -> MTBDD;
        pub fn Sylvan_mtbdd_uapply(dd: MTBDD, op: MTBDD_UAPPLY_OP, param: usize) -> MTBDD;

        pub fn Sylvan_mtbdd_abstract_plus(dd: MTBDD, v: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_abstract_max(dd: MTBDD, v: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_abstract_min(dd: MTBDD, v: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_and_abstract_plus(a: MTBDD, b: MTBDD, vars: MTBDD) -> MTBDD;

        pub fn Sylvan_mtbdd_compose(dd: MTBDD, map: MTBDDMAP) -> MTBDD;
        pub fn Sylvan_mtbdd_strict_threshold_double(dd: MTBDD, value: c_double) -> MTBDD;
        pub fn Sylvan_mtbdd_equal_norm_d(a: MTBDD, b: MTBDD, epsilon: c_double) -> MTBDD;

        pub fn Sylvan_mtbdd_satcount(dd: MTBDD, nvars: usize) -> c_double;
        pub fn Sylvan_mtbdd_nodecount(dd: MTBDD) -> usize;

        pub fn Sylvan_set_empty() -> MTBDD;
        pub fn Sylvan_set_add(set: MTBDD, var: BDDVAR) -> MTBDD;
        pub fn Sylvan_map_empty() -> MTBDDMAP;
        pub fn Sylvan_map_add(map: MTBDDMAP, key: BDDVAR, value: MTBDD) -> MTBDDMAP;

        pub fn Sylvan_mtbdd_protect(ptr: *mut MTBDD);
        pub fn Sylvan_mtbdd_unprotect(ptr: *mut MTBDD);
        pub fn Sylvan_mtbdd_refs_push(mtbdd: MTBDD) -> MTBDD;
        pub fn Sylvan_mtbdd_refs_pop(amount: c_long);
    }
}
