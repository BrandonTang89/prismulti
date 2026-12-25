#include "sylvan-wrapper.h"

/* Lace runtime */
void Lace_start(unsigned int n_workers, size_t dqsize) {
    lace_start(n_workers, dqsize);
}

void Lace_stop(void) {
    lace_stop();
}

unsigned int Lace_workers(void) {
    return lace_workers();
}

int Lace_is_worker(void) {
    return lace_is_worker();
}

struct lace_par_for_ctx {
    size_t grain;
    lace_for_cb cb;
    const void *user_ctx;
};

VOID_TASK_3(lace_parallel_for_rec, size_t, start, size_t, end, const struct lace_par_for_ctx *, pctx) {
    size_t len = end - start;
    if (len <= pctx->grain) {
        for (size_t i = start; i < end; i++) {
            pctx->cb(i, pctx->user_ctx);
        }
        return;
    }
    size_t mid = start + len / 2;
    SPAWN(lace_parallel_for_rec, start, mid, pctx);
    CALL(lace_parallel_for_rec, mid, end, pctx);
    SYNC(lace_parallel_for_rec);
}

void Lace_parallel_for(size_t start, size_t end, size_t grain, lace_for_cb cb, const void *ctx) {
    if (start >= end) {
        return;
    }
    struct lace_par_for_ctx pctx = { grain == 0 ? 1 : grain, cb, ctx };
    RUN(lace_parallel_for_rec, start, end, &pctx);
}

/* Sylvan common */
void Sylvan_set_limits(size_t memory_cap, int table_ratio, int initial_ratio) {
    sylvan_set_limits(memory_cap, table_ratio, initial_ratio);
}

void Sylvan_init_package(void) {
    sylvan_init_package();
}

void Sylvan_gc(void) {
    sylvan_gc();
}

void Sylvan_clear_cache(void) {
    sylvan_clear_cache();
}

/* Sylvan custom multi-terminal registry */
void Sylvan_init_mt(void) {
    sylvan_init_mt();
}

/* Sylvan BDD */
void Sylvan_set_granularity(int granularity) {
    sylvan_set_granularity(granularity);
}

int Sylvan_get_granularity(void) {
    return sylvan_get_granularity();
}

BDD Sylvan_not(BDD a) {
    return sylvan_not(a);
}

BDD Sylvan_and(BDD a, BDD b) {
    return sylvan_and(a, b);
}

BDD Sylvan_or(BDD a, BDD b) {
    return sylvan_or(a, b);
}

BDD Sylvan_xor(BDD a, BDD b) {
    return sylvan_xor(a, b);
}

BDD Sylvan_equiv(BDD a, BDD b) {
    return sylvan_equiv(a, b);
}

BDD Sylvan_exists(BDD a, BDDSET vars) {
    return sylvan_exists(a, vars);
}

BDD Sylvan_and_exists(BDD a, BDD b, BDDSET vars) {
    return sylvan_and_exists(a, b, vars);
}

BDD Sylvan_compose(BDD f, BDDMAP m) {
    return sylvan_compose(f, m);
}

BDD Sylvan_restrict(BDD f, BDD c) {
    return sylvan_restrict(f, c);
}

/* Sylvan MTBDD */
void Sylvan_init_mtbdd(void) {
    sylvan_init_mtbdd();
}

void Sylvan_init_bdd(void) {
    sylvan_init_bdd();
}

MTBDD Sylvan_ithvar(uint32_t var) {
    return sylvan_ithvar(var);
}

MTBDD Sylvan_mtbdd_ithvar(uint32_t var) {
    return mtbdd_ithvar(var);
}

uint32_t Sylvan_var(MTBDD node) {
    return sylvan_var(node);
}

MTBDD Sylvan_low(MTBDD node) {
    return sylvan_low(node);
}

MTBDD Sylvan_high(MTBDD node) {
    return sylvan_high(node);
}

int Sylvan_mtbdd_isleaf(MTBDD mtbdd) {
    return mtbdd_isleaf(mtbdd);
}

int Sylvan_mtbdd_hascomp(MTBDD dd) {
    return mtbdd_hascomp(dd);
}

MTBDD Sylvan_mtbdd_comp(MTBDD dd) {
    return mtbdd_comp(dd);
}

MTBDD Sylvan_mtbdd_double(double value) {
    return mtbdd_double(value);
}

double Sylvan_mtbdd_getdouble(MTBDD terminal) {
    return mtbdd_getdouble(terminal);
}

MTBDD Sylvan_mtbdd_plus(MTBDD a, MTBDD b) {
    return mtbdd_plus(a, b);
}

MTBDD Sylvan_mtbdd_minus(MTBDD a, MTBDD b) {
    return mtbdd_minus(a, b);
}

MTBDD Sylvan_mtbdd_times(MTBDD a, MTBDD b) {
    return mtbdd_times(a, b);
}

MTBDD Sylvan_mtbdd_min(MTBDD a, MTBDD b) {
    return mtbdd_min(a, b);
}

MTBDD Sylvan_mtbdd_max(MTBDD a, MTBDD b) {
    return mtbdd_max(a, b);
}

MTBDD Sylvan_mtbdd_ite(MTBDD f, MTBDD g, MTBDD h) {
    return mtbdd_ite(f, g, h);
}

MTBDD Sylvan_mtbdd_apply(MTBDD a, MTBDD b, mtbdd_apply_op op) {
    return mtbdd_apply(a, b, op);
}

MTBDD Sylvan_mtbdd_applyp(MTBDD a, MTBDD b, size_t p, mtbdd_applyp_op op, uint64_t opid) {
    return mtbdd_applyp(a, b, p, op, opid);
}

MTBDD Sylvan_mtbdd_uapply(MTBDD dd, mtbdd_uapply_op op, size_t param) {
    return mtbdd_uapply(dd, op, param);
}

MTBDD Sylvan_mtbdd_abstract_plus(MTBDD dd, MTBDD v) {
    return mtbdd_abstract_plus(dd, v);
}

MTBDD Sylvan_mtbdd_abstract_max(MTBDD dd, MTBDD v) {
    return mtbdd_abstract_max(dd, v);
}

MTBDD Sylvan_mtbdd_abstract_min(MTBDD dd, MTBDD v) {
    return mtbdd_abstract_min(dd, v);
}

MTBDD Sylvan_mtbdd_and_abstract_plus(MTBDD a, MTBDD b, MTBDD vars) {
    return mtbdd_and_abstract_plus(a, b, vars);
}

MTBDD Sylvan_mtbdd_compose(MTBDD dd, MTBDDMAP map) {
    return mtbdd_compose(dd, map);
}

MTBDD Sylvan_mtbdd_strict_threshold_double(MTBDD dd, double value) {
    return mtbdd_strict_threshold_double(dd, value);
}

MTBDD Sylvan_mtbdd_equal_norm_d(MTBDD a, MTBDD b, double epsilon) {
    return mtbdd_equal_norm_d(a, b, epsilon);
}

double Sylvan_mtbdd_satcount(MTBDD dd, size_t nvars) {
    return mtbdd_satcount(dd, nvars);
}

size_t Sylvan_mtbdd_nodecount(MTBDD dd) {
    return mtbdd_nodecount(dd);
}

MTBDD Sylvan_set_empty(void) {
    return sylvan_set_empty();
}

MTBDD Sylvan_set_add(MTBDD set, uint32_t var) {
    return sylvan_set_add(set, var);
}

MTBDDMAP Sylvan_map_empty(void) {
    return sylvan_map_empty();
}

MTBDDMAP Sylvan_map_add(MTBDDMAP map, uint32_t key, MTBDD value) {
    return sylvan_map_add(map, key, value);
}

void Sylvan_mtbdd_protect(MTBDD *ptr) {
    mtbdd_protect(ptr);
}

void Sylvan_mtbdd_unprotect(MTBDD *ptr) {
    mtbdd_unprotect(ptr);
}

MTBDD Sylvan_mtbdd_refs_push(MTBDD mtbdd) {
    return mtbdd_refs_push(mtbdd);
}

void Sylvan_mtbdd_refs_pop(long amount) {
    mtbdd_refs_pop(amount);
}
