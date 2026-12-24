
## Markov Decision Processes (MDPs)
### Model Structure and Semantics
MDPs are single-agent models where at every state, the agent selects one of the enabled actions, and the system transitions to the next state based on the probabilistic update of that action.

Like in DTMCs, a MDP model consists of modules, each with local variables and commands. Each command contains a single action label, a guard, and a probabilistic update. 

For each action label $a$, let $\overline{M}_a$ be the set of modules containing at least one command with label $a$. Action $a$ is enabled in state $s$ if every module $m \in \overline{M}_a$ has at least one enabled $a$-command. When $a$ is chosen, each $m \in \overline{M}_a$ executes one of its enabled $a$-commands (producing the independent product of their probability distributions), while all modules $m \notin \overline{M}_a$ remain unchanged.

Commands without an action label (`[]`) act as module-private asynchronous transitions: only the owning module updates while all other modules stutter, and multiple enabled unlabeled commands in a module form distinct nondeterministic choices.

States with no available actions are called "dead-end" states. We add a self-loop with probability 1 to each dead-end state to ensure that the transition relation is total.

**Restriction on `NaN` / `±Inf` values:** As with DTMCs, arithmetic expressions in guards, update probabilities, assignments, and state formulas must not produce IEEE-754 `NaN` or `±Inf` values (e.g., via division by zero) for *any* state-variable bit encoding—**even on unreachable states or out-of-range variable bit patterns**. Expressions are translated over the full DD bit-vector domain before reachability filtering, `dd::add_divide` performs unguarded `f64` division, and `NaN` leaves break `=`, `<=`, `>=` comparisons (which negate strict `<`/`>` thresholds) and utilities like `dd::terminal_values`.

### Semantic Analysis Notes
Unlabeled commands remain unmutated (`labels == []`) in the AST and are tracked separately from explicit actions in `BasicModelInfo` (`explicit_actions`, `modules_of_act`, `act_cmd_counts`, `async_cmd_counts`). This avoids synthetic label collisions and keeps the AST clean for future features like transition rewards (`[]`), SMGs, and CSGs. Renamed modules simultaneously rename variables, expressions, and explicit action labels while leaving unlabeled commands unlabeled.

### Properties
We support the following types of properties for MDPs:
```text
Pmax=? [psi]                [Maximum probability of satisfying psi]
Pmin=? [psi]                [Minimum probability of satisfying psi]

psi := X phi                [Next state satisfies phi]
     | phi_1 U phi_2        [phi_2 is eventually satisfied,
                             and phi_1 is satisfied until then]
     | phi_1 U<=k phi_2     [phi_2 is satisfied within the next k steps,
                             and phi_1 is satisfied until then (also U<k)]
     | phi_1 R phi_2        [phi_2 holds until phi_1 holds, or forever]
     | phi_1 R<=k phi_2     [Bounded release over the next k steps (also R<k)]
     | F phi | F<=k phi     [F phi = true U phi (also F<k)]
     | G phi | G<=k phi     [G phi = false R phi (also G<k)]
```
where `phi` are expressions over state variables (and declared `label` references). Strict upper bounds `< k` are desugared during parsing to `<= (k - 1)`. Reward queries (`Rmax=?`, `Rmin=?`) are parsed and reported as unsupported during checking.

### Symbolic Representation
We represent an MDP as a 3D MTBDD $T(s, a, s') \in [0, 1]$ stored in [SymbolicMDP](../src/symbolic_mdp.rs), alongside its 0-1 support $T_{01}(s, a, s')$ and valid `(state, choice)` BDD $M(s, a) = \exists s'.\, T_{01}(s, a, s')$.

Following Parker's thesis (Ch. 4.2), nondeterministic choice variables $A = (A_{\text{sel}}, A_{\text{local}})$ are allocated at the top of the DD ordering above the interleaved $(s_i, s'_i)$ state variables:
- $A_{\text{sel}}$ selects between the $K + U$ mutually exclusive action groups (explicit actions plus modules with unlabeled commands).
- $A_{\text{local}}$ is a shared local-choice pool sized to $\max(\max_m \text{bits}(|C_{m,\tau}|),\; \max_a \sum_{m \in \overline{M}_a} \text{bits}(|C_{m,a}|))$ so modules participating in the same synchronising action get disjoint local slices (producing the exact Cartesian product), while unused local bits are pinned to `0`.

Reachability projects out $A$ once ($R_{01}(s, s') = \exists a.\, T_{01}(s, a, s')$) before running BFS; reachable dead-end states receive a single canonical self-loop at `nd_zero(a)` with probability 1.

### Algorithms
Symbolic MDP checking lives in [src/sym_check/mdp.rs](../src/sym_check/mdp.rs) and implements the algorithms from Parker's thesis (Ch. 5, Sections 5.1--5.3), paired with `prismulti`'s Coudert--Madre `(MT)BDD` `restrict` optimizations (see [dd_restrict.md](dd_restrict.md)):

- **Resolving nondeterminism:** Given $W(s, a) = \sum_{s'} T_{\text{act}}(s, a, s') \cdot V(s')$, `Pmax` masks `W` to $M_{\text{act}}(s, a)$ before `add_max_abstract` over $A$; `Pmin` replaces invalid choices $(s, a) \notin M_{\text{act}}(s, a)$ with finite sentinel `2.0` via `add_ite` before `add_min_abstract` and masking to active states.
- **Next (`Popt=? [X phi]`):** Matrix-vector multiply `T` with `swap(I_phi, S -> S')`, then resolve nondeterminism over $A$.
- **Bounded Until (`Popt=? [phi1 U<=k phi2]`):** Restrict $T_?$ on $(S_{\text{yes}} \cup S_?)'$ (no fix-up needed) and $M_?(s, a)$ (fixed up by `resolve_nd_choice`), then iterate $k$ Bellman backups $V_i = I_{S_{\text{yes}}} + \operatorname*{opt}_{a \in M_?} \sum_{s'} T_?(s, a, s') V_{i-1}(s')$.
- **Unbounded Until (`Popt=? [phi1 U phi2]`):**
  - Precomputation over `bdd_restrict`-minimised $T_{01}$ / $R_{01}$ and $M$: `Prob0E` + `Prob1A` for `Pmin`; `Prob0A` + nested fixpoint `Prob1E` for `Pmax`.
  - Value iteration on $S_? = S_R \setminus (S_{\text{no}} \cup S_{\text{yes}})$ with the same `add_restrict` setup, starting from $I_{S_{\text{yes}}}$ until sup-norm $\le \epsilon$ (exiting immediately with 0 iterations when $S_? = \emptyset$).
- **Release (`R`, `R<=k`, `G`, `G<=k`):** Reduced to until via max/min duality: $P_{\text{opt}}[\phi_1\; R\; \phi_2] = 1 - P_{\text{opt.flip()}}[\neg\phi_1\; U\; \neg\phi_2]$.

### Detailed Technical Documentation (Typst)
- [docs/mdp_end_to_end.typ](mdp_end_to_end.typ) covers the full end-to-end MDP pipeline (CLI, parsing, analysis, symbolic construction, reachability, `Prob0`/`Prob1` precomputation, `(MT)BDD` restrict soundness, value iteration, worked traces, and manual verification commands).
- [docs/mdp_construction.typ](mdp_construction.typ) provides a dedicated mathematical derivation and worked bit-level example for 3D symbolic MDP decision diagram construction.
