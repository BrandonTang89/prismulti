#ifndef SYLVAN_WRAPPER_PRISMULTI_H
#define SYLVAN_WRAPPER_PRISMULTI_H

#include <stddef.h>
#include <stdint.h>
#include <sylvan.h>

/* Lace runtime */
typedef void (*lace_for_cb)(size_t index, const void *ctx);

void Lace_start(unsigned int n_workers, size_t dqsize);
void Lace_stop(void);
unsigned int Lace_workers(void);
int Lace_is_worker(void);
void Lace_parallel_for(size_t start, size_t end, size_t grain, lace_for_cb cb, const void *ctx);

/* Sylvan common */
void Sylvan_set_limits(size_t memory_cap, int table_ratio, int initial_ratio);
void Sylvan_init_package(void);
void Sylvan_gc(void);
void Sylvan_clear_cache(void);

/* Sylvan custom multi-terminal registry */
void Sylvan_init_mt(void);

/* Sylvan BDD */
void Sylvan_set_granularity(int granularity);
int Sylvan_get_granularity(void);
BDD Sylvan_not(BDD a);
BDD Sylvan_and(BDD a, BDD b);
BDD Sylvan_or(BDD a, BDD b);
BDD Sylvan_xor(BDD a, BDD b);
BDD Sylvan_equiv(BDD a, BDD b);
BDD Sylvan_exists(BDD a, BDDSET vars);
BDD Sylvan_and_exists(BDD a, BDD b, BDDSET vars);
BDD Sylvan_compose(BDD f, BDDMAP m);
BDD Sylvan_restrict(BDD f, BDD c);

/* Sylvan MTBDD */
void Sylvan_init_mtbdd(void);
void Sylvan_init_bdd(void);

MTBDD Sylvan_ithvar(uint32_t var);
MTBDD Sylvan_mtbdd_ithvar(uint32_t var);

uint32_t Sylvan_var(MTBDD node);
MTBDD Sylvan_low(MTBDD node);
MTBDD Sylvan_high(MTBDD node);

int Sylvan_mtbdd_isleaf(MTBDD mtbdd);
int Sylvan_mtbdd_hascomp(MTBDD dd);
MTBDD Sylvan_mtbdd_comp(MTBDD dd);

MTBDD Sylvan_mtbdd_double(double value);
double Sylvan_mtbdd_getdouble(MTBDD terminal);

MTBDD Sylvan_mtbdd_plus(MTBDD a, MTBDD b);
MTBDD Sylvan_mtbdd_minus(MTBDD a, MTBDD b);
MTBDD Sylvan_mtbdd_times(MTBDD a, MTBDD b);
MTBDD Sylvan_mtbdd_min(MTBDD a, MTBDD b);
MTBDD Sylvan_mtbdd_max(MTBDD a, MTBDD b);
MTBDD Sylvan_mtbdd_ite(MTBDD f, MTBDD g, MTBDD h);

MTBDD Sylvan_mtbdd_apply(MTBDD a, MTBDD b, mtbdd_apply_op op);
MTBDD Sylvan_mtbdd_applyp(MTBDD a, MTBDD b, size_t p, mtbdd_applyp_op op, uint64_t opid);
MTBDD Sylvan_mtbdd_uapply(MTBDD dd, mtbdd_uapply_op op, size_t param);

MTBDD Sylvan_mtbdd_abstract_plus(MTBDD dd, MTBDD v);
MTBDD Sylvan_mtbdd_abstract_max(MTBDD dd, MTBDD v);
MTBDD Sylvan_mtbdd_abstract_min(MTBDD dd, MTBDD v);
MTBDD Sylvan_mtbdd_and_abstract_plus(MTBDD a, MTBDD b, MTBDD vars);

MTBDD Sylvan_mtbdd_compose(MTBDD dd, MTBDDMAP map);
MTBDD Sylvan_mtbdd_strict_threshold_double(MTBDD dd, double value);
MTBDD Sylvan_mtbdd_equal_norm_d(MTBDD a, MTBDD b, double epsilon);

double Sylvan_mtbdd_satcount(MTBDD dd, size_t nvars);
size_t Sylvan_mtbdd_nodecount(MTBDD dd);

MTBDD Sylvan_set_empty(void);
MTBDD Sylvan_set_add(MTBDD set, uint32_t var);
MTBDDMAP Sylvan_map_empty(void);
MTBDDMAP Sylvan_map_add(MTBDDMAP map, uint32_t key, MTBDD value);

void Sylvan_mtbdd_protect(MTBDD *ptr);
void Sylvan_mtbdd_unprotect(MTBDD *ptr);
MTBDD Sylvan_mtbdd_refs_push(MTBDD mtbdd);
void Sylvan_mtbdd_refs_pop(long amount);

#endif
