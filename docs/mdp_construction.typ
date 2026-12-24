#set page(
  paper: "a4",
  margin: (x: 2.2cm, y: 2.2cm),
  numbering: "1 / 1",
)
#set text(font: "New Computer Modern", size: 10.5pt)
#set par(justify: true, leading: 0.62em)
#set heading(numbering: "1.1.")
#show link: set text(fill: rgb("#1d4ed8"))
#show raw.where(block: false): it => box(
  fill: luma(242),
  inset: (x: 3pt, y: 1pt),
  outset: (y: 1pt),
  radius: 2pt,
  it,
)
#show raw.where(block: true): it => block(
  width: 100%,
  fill: luma(246),
  stroke: (left: 2.5pt + rgb("#475569")),
  inset: 9pt,
  radius: 3pt,
  it,
)

#let callout(title, accent: rgb("#1d4ed8"), fill: rgb("#eff6ff"), body) = block(
  width: 100%,
  fill: fill,
  stroke: (left: 3pt + accent),
  inset: 10pt,
  radius: 3pt,
  [
    #text(weight: "bold", fill: accent)[#title] \
    #body
  ],
)

#let coderef(path, label) = link(path, raw(label))

#align(center)[
  #text(size: 18pt, weight: "bold")[Symbolic MDP Decision Diagram Construction in `prismulti`] \
  #v(0.3em)
  #text(size: 10.5pt, fill: luma(90))[
    Input Contract, Mathematical Formulation, Worked Example, and Code Walkthrough \
    Reference: Dave Parker, _Implementation of Symbolic Model Checking for Probabilistic Systems_ (PhD Thesis, Ch. 3--4)
  ]
]

#v(0.8em)

= High-Level Pipeline Overview

Constructing a symbolic Markov Decision Process (MDP) in `prismulti` turns a parsed, semantically analyzed PRISM model (`MDPAst` + `MDPModelInfo`) into a `SymbolicMDP` holding three decision diagrams over Sylvan:

- the *3D transition ADD* $T(s, a, s') in [0, 1]$,
- its *0--1 BDD support* $T_(01)(s, a, s')$, and
- the *valid state--choice BDD* $M(s, a)$.

The end-to-end entry point is `build_symbolic_mdp` in #coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:552-559"), which executes four sequential phases:

#align(center)[
  #table(
    columns: (auto, 1fr, auto),
    inset: 7pt,
    align: (center, left, left),
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*Phase*], [*What Happens*], [*Implementation*],
    [0. Input],
    [Receive normalized `MDPAst` and deterministic `MDPModelInfo`.],
    [#coderef("../src/analyze.rs", "src/analyze.rs:42-57")],

    [1. Variables],
    [Allocate nondeterministic choice bits $A = (A_"sel", A_"local")$ at the *top* of the DD, then interleaved state bits $(s_i, s'_i)$ below.],
    [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:369-443") \ #coderef(
        "../src/symbolic_state_space.rs",
        "src/symbolic_state_space.rs:73-155",
      )],

    [2. Local Modules],
    [Translate each module's stutter identity $"ident"_m$ and every command $T_c(s, s'_m)$ independently.],
    [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:197-313")],

    [3. Assembly],
    [Compose modules action-group by action-group into $T(s, a, s')$ using disjoint local bit slices and zero-pinned unused bits (no `unif`).],
    [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:447-550")],

    [4. Reachability],
    [Project out $A$, run forward BFS from $"init"(s)$, filter unreachable states, build $T_(01)$ and $M(s, a)$, and add canonical dead-end self-loops.],
    [#coderef("../src/reachability.rs", "src/reachability.rs:61-79") \ #coderef(
        "../src/symbolic_mdp.rs",
        "src/symbolic_mdp.rs:146-232",
      )],
  )
]

= Input Contract: What AST + Semantic Analysis Gives Us

Before symbolic construction begins, `parse_mdp` (#coderef("../src/parser.rs", "src/parser.rs:23-25")) and `analyse_mdp` (#coderef("../src/analyze.rs", "src/analyze.rs:42-57")) produce two objects: `ast: MDPAst` and `info: MDPModelInfo` (an alias for `BasicModelInfo`).

== Data Structures Received

1. *`MDPAst` (`Ast<Mdp>`)* in #coderef("../src/ast.rs", "src/ast.rs:6-31"):
  - `modules: Vec<Module>` --- every module has `name`, `local_vars: Vec<VarDecl>`, and `commands: Vec<Command>`.
  - Each `Command` (#coderef("../src/ast.rs", "src/ast.rs:112-116")) has:
    - `labels: Vec<String>` --- either empty `[]` (unlabeled / asynchronous) or a single explicit action label `[a]`.
    - `guard: Box<Expr>` --- boolean state expression over current-state variables.
    - `updates: Vec<ProbUpdate>` --- probabilistic branches `prob : (x' = e_1) & ... & (y' = e_k)`.
  - `properties: Vec<MDPProperty>` --- folded, label-expanded, type-checked queries (`Pmin=?`, `Pmax=?`, etc.).

2. *`MDPModelInfo` (`BasicModelInfo`)* in #coderef("../src/analyze.rs", "src/analyze.rs:7-65"):
  - `module_names: Vec<String>` --- all module names in declaration order (including expanded renamed modules).
  - `explicit_actions: Vec<String>` --- all explicit action labels in *deterministic first-appearance order* (never relies on `HashMap` iteration order).
  - `modules_of_act: HashMap<String, Vec<String>>` --- for each explicit action $a$, the participating module set $overline(M)_a$ in module declaration order (deduplicated). Unlabeled commands are *not* inserted here.
  - `async_cmd_counts: HashMap<String, usize>` --- for each module $m$, the count $|C_(m, tau)|$ of unlabeled (`[]`) commands in $m$. Helper `info.async_modules()` returns all modules with $|C_(m, tau)| > 0$ in declaration order.
  - `act_cmd_counts: HashMap<String, HashMap<String, usize>>` --- for each explicit action $a$ and participating module $m in overline(M)_a$, the count $|C_(m, a)|$ of $a$-commands in $m$ (via `info.cmd_count_for_action(act, m)`).
  - `module_of_var: HashMap<String, String>` --- owning module of each local variable (disjoint across modules).
  - `var_bounds: HashMap<String, (i32, i32)>` --- integer range $[l_v, h_v]$ for every variable (`(0, 1)` for `bool`).

== Guarantees Established Before Construction

Semantic analysis (`analyse_basic_model`, #coderef("../src/analyze.rs", "src/analyze.rs:947-1180")) enforces every invariant below so symbolic construction does not have to re-validate them:

- *Renamed modules are already expanded* (`expand_renamed_modules`, #coderef("../src/analyze.rs", "src/analyze.rs:780-820")): variables, expressions, *and* explicit action labels (`command.labels`) have been simultaneously renamed while unlabeled commands stay `[]`.
- *All constants are resolved and folded*: variable bounds (`lo`, `hi`) and initial values (`init`) are folded literals with `lo <= init <= hi`.
- *All expressions are type-checked*: guards are `bool`, probabilities are numeric (`int`/`float`), assignments match variable types, and no unresolved `LabelRef` remains.
- *Every command has at most one label*: `cmd.labels.len() <= 1`. Unlabeled commands remain `[]` (no synthetic `__M_action__` strings exist).
- *Local variables are pairwise disjoint across modules*: every state variable belongs to exactly one module, though guards and update expressions may read any module's variables.

== Running Worked Example

To make every equation concrete, we trace the following 2-module MDP throughout this document:

```prism
mdp

module m1
    x : [0..1] init 0;
    [sync] x=0 -> 0.2 : (x'=0) + 0.8 : (x'=1);   // cmd 0 of (m1, sync)
    [sync] x=0 -> 1.0 : (x'=1);                  // cmd 1 of (m1, sync)
    []     x=1 -> 1.0 : (x'=1);                  // cmd 0 of (m1, async)
endmodule

module m2
    y : [0..2] init 0;
    [sync] y=0 -> 0.5 : (y'=1) + 0.5 : (y'=2);   // cmd 0 of (m2, sync)
    [sync] y=0 -> 1.0 : (y'=1);                  // cmd 1 of (m2, sync)
    // Note: when y=2 and x=0, no command is enabled -> reachable dead-end state!
endmodule
```

From semantic analysis, `BasicModelInfo` hands us:
- `module_names = ["m1", "m2"]`, `var_bounds = {"x": (0, 1), "y": (0, 2)}`.
- `explicit_actions = ["sync"]` ($K = 1$), `modules_of_act["sync"] = ["m1", "m2"]`.
- `act_cmd_counts["sync"] = {"m1": 2, "m2": 2}`.
- `async_cmd_counts = {"m1": 1}` so `async_modules() = ["m1"]` ($U = 1$).

= Target Mathematical Object: What `SymbolicMDP` Represents

In a DTMC, each state $s$ has one outgoing distribution, represented by a 2D ADD $P(s, s')$. In an MDP, a state $s$ can have *multiple competing distributions* (nondeterministic choices). We index choices with a Boolean vector $a in {0, 1}^(B_"nd")$ and store three core DDs inside `SymbolicMDP` (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:14-44")):

$
                 T & : S times A times S' -> [0, 1]      & quad & "(ADD: transition probabilities)" \
  T_(01)(s, a, s') & = [T(s, a, s') > 0]                 & quad & "(BDD: 0--1 transition support)" \
           M(s, a) & = exists s'. space T_(01)(s, a, s') & quad & "(BDD: valid state--choice pairs)"
$

Alongside these, `SymbolicMDP` embeds `SymbolicStateSpace` (#coderef("../src/symbolic_state_space.rs", "src/symbolic_state_space.rs:16-48")) via `Deref`/`DerefMut`, providing the shared Sylvan `DDManager`, current/next variable encodings, `init(s)`, `curr_next_identity(s, s')`, and `reachable(s)`.

#callout("Why M(s, a) is essential for MDPs")[
  Not every bit vector $a in {0, 1}^(B_"nd")$ corresponds to an enabled command in state $s$. Invalid $(s, a)$ pairs have $T(s, a, s') = 0$ for all $s'$. During `Pmax` model checking, `add_max_abstract` over $A$ ignores these zeros safely because probabilities are non-negative. During `Pmin` model checking, naively calling `add_min_abstract` would spuriously pick $0.0$ from an unused choice unless invalid choices are masked out using $M(s, a)$ (Parker Ch. 5.3).
]

= Phase 1: DD Variable Allocation and Ordering

In Sylvan, smaller `BDDVAR` indices sit *higher* (closer to the root) in the decision diagram. Following Parker Ch. 4.2.2, we allocate variables in *three contiguous layers from top to bottom*:

#align(center)[
  #table(
    columns: (auto, auto, 1fr),
    inset: 7pt,
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else if y == 1 { rgb("#eff6ff") } else if y == 2 { rgb("#f0fdf4") } else {
      rgb("#fefce8")
    },
    [*Layer*], [*DD Variables*], [*Purpose*],
    [1 (Top)],
    [$A_"sel"$ (`nd_sel_0 ..`)],
    [Selects which mutually exclusive *action group* fires ($K$ explicit actions + $U$ async modules).],

    [2 (Middle)],
    [$A_"local"$ (`nd_loc_0 ..`)],
    [Shared local-choice bit pool distinguishing simultaneously enabled commands within the selected action group.],

    [3 (Bottom)],
    [$(s_0, s'_0, s_1, s'_1, dots)$],
    [Interleaved current/next bits for every model variable (identical to `SymbolicDTMC`).],
  )
]

== Bit-Count Formulas

Define the bit width needed to distinguish $n$ alternatives (`bits_needed`, #coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:36-42")):
$
  "bits"(n) = cases(
    0 & "if" n <= 1,
    ceil(log_2 n) & "if" n >= 2.
  )
$

Let $K = |"explicit_actions"|$ and $U = |"async_modules"|$. There are $K + U$ mutually exclusive *action groups* in deterministic order:
- selector indices $0, dots, K - 1$ for explicit actions `info.explicit_actions[0..K]`,
- selector indices $K, dots, K + U - 1$ for asynchronous command groups `info.async_modules()[0..U]`.

We allocate:
$
    B_"sel" & = "bits"(K + U), \
  B_"local" & = max(
                max_(m in "async") "bits"(|C_(m, tau)|), quad
                max_(a in "Act") sum_(m in overline(M)_a) "bits"(|C_(m, a)|)
              ), \
     B_"nd" & = B_"sel" + B_"local".
$

=== Why `max` Across Action Groups, but `sum` Across Synchronising Modules?

- *Across different action groups* (different `sel` codes): only *one* action group can fire in any single step. Because their selector cubes are mutually disjoint, they can safely reuse the exact same $A_"local"$ bit positions — hence `max`.
- *Across modules participating in the same synchronising action $a$*: every $m in overline(M)_a$ chooses one of its enabled $a$-commands *simultaneously*, producing the Cartesian product $product_(m in overline(M)_a) C_(m, a)$. Each participating module therefore needs its own *disjoint slice* of $A_"local"$ — hence `sum`.
- *Degenerate case ($B_"nd" = 0$)*: if $K + U <= 1$ and every module has at most 1 command per action group, then $B_"sel" = B_"local" = 0$, `nd_var_indices` is empty, and `nd_var_set` is `dd::var_set_empty()`.

=== Why Place $A$ Above $(S, S')$? (Parker Ch. 4.2.2)

1. Below a fixed action encoding $a$, the remaining DD over $(S, S')$ has the exact compact structure of a single-action DTMC transition matrix, avoiding duplicating state subtrees across choices.
2. During model checking, `add_max_abstract` / `add_min_abstract` over $A$ collapse only the top $B_"nd"$ levels of the diagram.
3. The swap map `curr_to_next_map` swaps only $S <-> S'$ and leaves $A$ untouched.

== Worked Example: Allocated Variables

For our running example ($K = 1$, $U = 1$, $|C_("m1","sync")| = 2$, $|C_("m2","sync")| = 2$, $|C_("m1",tau)| = 1$):
- $B_"sel" = "bits"(1 + 1) = 1$ bit (`nd_sel_0`: index `0`, where `0` = `sync`, `1` = `async(m1)`).
- $B_"local" = max("bits"(1), "bits"(2) + "bits"(2)) = max(0, 1 + 1) = 2$ bits (`nd_loc_0`, `nd_loc_1`: indices `1, 2`).
- State variable `x` ($[0..1]$, 1 bit): `curr = [3]`, `next = [4]`.
- State variable `y` ($[0..2]$, 2 bits): `curr = [5, 7]`, `next = [6, 8]`.

*Code:* `allocate_mdp_dd_vars` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:369-443")) allocates `nd_sel` and `nd_local` first on `mdp.state.mgr`, builds `nd_var_set`, and then calls `mdp.state.allocate_state_vars(&mdp.ast.modules)` (#coderef("../src/symbolic_state_space.rs", "src/symbolic_state_space.rs:73-155")) so state bits sit strictly below $A$.

= Phase 2: Local Module and Command Translation

Before combining modules, each module $m$ is translated independently into a `SymbolicModule` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:25-33")), sharing the exact same code used for DTMCs:

1. *Variable Value Encoding:* For variable $v$ with lower bound $l_v$ and bit vector $bold(b)_v = (b_0, dots, b_(w-1))$ (LSB to MSB), its integer value ADD is
  $
    "val"(v) = l_v + sum_(k=0)^(2^w - 1) k dot bb(1)[bold(b)_v = k]
  $
  implemented by `dd::get_encoding` (#coderef("../src/dd_manager/dd.rs", "src/dd_manager/dd.rs:733-759")) + `get_variable_encoding` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:45-64")).

2. *Expressions:* `translate_expr_in_state` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:67-146")) recursively maps arithmetic (`+`, `-`, `*`, `/`), comparisons (`=`, `!=`, `<`, `<=`, `>`, `>=`), boolean connectives (`!`, `&`, `|`), and ternaries (`? :`) to Sylvan ADD/BDD operations.

3. *Update Branch with Local Stuttering:* For one probabilistic branch $r$ with probability expression $p_(c,r)$ and assignments $A_(c,r)$ (`translate_update`, #coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:169-214")), let $V_m$ be $m$'s local variables and $W_(c,r) subset.eq V_m$ be the variables explicitly assigned on the LHS of `(v' = ...)`:
  $
    U_(c,r)(s, s'_m) = p_(c,r)(s) dot (product_(e in A_(c,r)) bb(1)[e(s, s'_m)]) dot (product_(v in V_m without W_(c,r)) bb(1)[s'_v = s_v]).
  $
  Every unassigned local variable of $m$ automatically keeps its current value ($s'_v = s_v$).

4. *Single Command:* `translate_command` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:217-235")) multiplies the guard indicator by the sum of its probabilistic update branches:
  $
    T_c(s, s'_m) = bb(1)[g_c(s)] dot sum_(r) U_(c,r)(s, s'_m).
  $
  Notice that if $g_c(s) = "false"$, then $T_c(s, s'_m) = 0$ for all $s'_m$.

5. *Module Identity & Grouping:* `translate_module` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:238-287")) builds the module stutter ADD
  $
    "ident"_m(s_m, s'_m) = product_(v in V_m) bb(1)[s'_v = s_v]
  $
  and partitions translated commands (preserving source order) into `async_commands` (`[]`) and `commands_by_action[a]` (`[a]`).

== Worked Example: Local ADDs

- Module `m1`: $"ident"_("m1") = bb(1)[x' = x]$, `commands_by_action["sync"] = [T_{m1,0}, T_{m1,1}]`, `async_commands = [T_{m1,tau}]`:
  - $T_("m1",0) = bb(1)[x=0] dot (0.2 dot bb(1)[x'=0] + 0.8 dot bb(1)[x'=1])$
  - $T_("m1",1) = bb(1)[x=0] dot (1.0 dot bb(1)[x'=1])$
  - $T_("m1",tau) = bb(1)[x=1] dot (1.0 dot bb(1)[x'=1])$
- Module `m2`: $"ident"_("m2") = bb(1)[y' = y]$, `commands_by_action["sync"] = [T_{m2,0}, T_{m2,1}]`, `async_commands = []`:
  - $T_("m2",0) = bb(1)[y=0] dot (0.5 dot bb(1)[y'=1] + 0.5 dot bb(1)[y'=2])$
  - $T_("m2",1) = bb(1)[y=0] dot (1.0 dot bb(1)[y'=1])$

= Phase 3: Compositional Action-Group Assembly

== Binary Cube Encoding Primitive

Given a slice of DD variables $bold(v) = (v_0, dots, v_(w-1))$ and an index $0 <= k < 2^w$, define the binary cube BDD (`dd::encode_index_bdd`, #coderef("../src/dd_manager/dd.rs", "src/dd_manager/dd.rs:703-724")):
$
  "enc"(bold(v), k) = and.big_(i=0)^(w-1) cases(
    v_i & "if bit" i "of" k "is" 1,
    not v_i & "if bit" i "of" k "is" 0,
  )
$
with $"enc"(emptyset, 0) = "true"$ (`bdd_one()`), and shorthand $"enc"_0(bold(v)) = "enc"(bold(v), 0)$ (`dd::encode_zero_bdd`, #coderef("../src/dd_manager/dd.rs", "src/dd_manager/dd.rs:729-731")).

== Assembling One Action Group

For each action group $g in {0, dots, K + U - 1}$ with participating module set $P_g$ and per-module command lists $L_(g,m)$ (either $P_g = overline(M)_a, L_(g,m) = C_(m,a)$ for explicit action $a$, or $P_g = {m}, L_(g,m) = C_(m,tau)$ for async module $m$), `build_mdp_action_group_trans` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:447-498")) computes:

1. Walk modules $m in cal(M)$ in declaration order with a running slice cursor `"offset" <- 0`:
  - If $m in P_g$: take $w_m = "bits"(|L_(g,m)|)$ fresh bits from $A_"local"$:
    $
      "slice"_m = A_"local"["offset" .. "offset" + w_m], quad "offset" <- "offset" + w_m.
    $
    Encode $m$'s local commands on $"slice"_m$:
    $
      T_(m, g)(s, "slice"_m, s'_m) = sum_(j=0)^(|L_(g,m)| - 1) bb(1)["enc"("slice"_m, j)] dot T_(L_(g,m)[j])(s, s'_m).
    $
  - If $m in.not P_g$: use $m$'s stutter identity $"ident"_m(s_m, s'_m)$.

2. Multiply all modules together:
  $
    "act_trans"_g = (product_(m in P_g) T_(m, g)(s, "slice"_m, s'_m)) dot (product_(m in.not P_g) "ident"_m(s_m, s'_m)).
  $

3. Constrain the selector bits to $g$ and *pin all remaining unused local bits to `0`*:
  $
    "prefix"_g(a) = "enc"(A_"sel", g) and "enc"_0(A_"local"["offset" .. B_"local"]).
  $

4. Sum all action groups into the global transition ADD (`translate_mdp`, #coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:501-549")):
  $
    T(s, a, s') = sum_(g=0)^(K + U - 1) bb(1)["prefix"_g(a)] dot "act_trans"_g.
  $

#callout("Critical Difference from DTMC Construction", accent: rgb("#b45309"), fill: rgb("#fffbeb"))[
  In `translate_dtmc` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:306-356")), all actions are summed directly into $P(s, s')$ and divided by row sums via `dd::unif` so concurrent actions are chosen uniformly at random. In `translate_mdp`, we *never* call `dd::unif`: each enabled command combination sits at its own distinct $a$-vector and already forms a normalized probability distribution summing to $1.0$.
]

== Why This Assembly Is Mathematically Exact

Expanding the product over participating modules $P_g = {m_1, dots, m_p}$ makes correctness transparent:
$
  product_(k=1)^(p) (sum_(j_k = 0)^(c_k - 1) bb(1)["enc"("slice"_(m_k), j_k)] dot T_(m_k, j_k)(s, s'_(m_k)))
  = sum_((j_1, dots, j_p)) bb(1)[and.big_(k=1)^p "enc"("slice"_(m_k), j_k)] dot product_(k=1)^(p) T_(m_k, j_k)(s, s'_(m_k)).
$

Four invariants follow immediately:
1. *No collisions across action groups:* For $g_1 != g_2$, $"enc"(A_"sel", g_1) and "enc"(A_"sel", g_2) = "false"$, so summing groups into $T$ is a disjoint union.
2. *Exact Cartesian product & independent probability product:* Because $"slice"_(m_1), dots, "slice"_(m_p)$ are *pairwise disjoint* subsets of $A_"local"$, every tuple $(j_1, dots, j_p)$ receives a unique bit pattern on $A_"local"$. Because the local variables $S'_(m_1), dots, S'_(m_p)$ are pairwise disjoint, multiplying $T_(m_k, j_k)$ multiplies branch probabilities independently ($p_1 dot p_2 dot dots.c dot p_p$).
3. *Automatic CSP synchronisation:* If *any* participating module $m_k in P_g$ has guard $g_(m_k, j_k)(s) = "false"$, then $T_(m_k, j_k) = 0$, zeroing the entire product for that tuple. Action $a$ produces nonzero transitions in state $s$ if and only if *every* $m in overline(M)_a$ has at least one enabled $a$-command.
4. *No phantom copies on unused local bits:* Pinning $A_"local"["offset"..B_"local"] = bold(0)$ ensures an action group using fewer than $B_"local"$ bits appears under *exactly one* encoding of the unused bits rather than $2^(B_"local" - "offset")$ duplicates.

== Worked Example: Resulting Bit Table Before Reachability

Recall $a = ("nd_sel_0", "nd_loc_0", "nd_loc_1")$:
- *Group $g = 0$ (`sync`, `nd_sel_0 = 0`):* `m1` gets `"slice" = [nd_loc_0]`, `m2` gets `"slice" = [nd_loc_1]`, `"offset" = 2` (no unused bits).
- *Group $g = 1$ (`async(m1)`, `nd_sel_0 = 1`):* `m1` has 1 command ($w = "bits"(1) = 0$), `m2` multiplies by $"ident"_("m2")$, `"offset" = 0`, so both unused bits `nd_loc_0, nd_loc_1` are pinned to `0`!

#align(center)[
  #table(
    columns: (auto, auto, auto, 1fr),
    inset: 6pt,
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*State $(x, y)$*],
    [*Choice $(a_"sel", a_"loc0", a_"loc1")$*],
    [*Origin*],
    [*Next-State Distribution $T(s, a, s')$*],

    [$(0, 0)$],
    [`(0, 0, 0)`],
    [`sync`: (`m1`\#0, `m2`\#0)],
    [$0.1 -> (0,1)$, $0.1 -> (0,2)$, $0.4 -> (1,1)$, $0.4 -> (1,2)$],

    [$(0, 0)$], [`(0, 0, 1)`], [`sync`: (`m1`\#0, `m2`\#1)], [$0.2 -> (0,1)$, $0.8 -> (1,1)$],
    [$(0, 0)$], [`(0, 1, 0)`], [`sync`: (`m1`\#1, `m2`\#0)], [$0.5 -> (1,1)$, $0.5 -> (1,2)$],
    [$(0, 0)$], [`(0, 1, 1)`], [`sync`: (`m1`\#1, `m2`\#1)], [$1.0 -> (1,1)$],
    [$(1, y)$], [`(1, 0, 0)`], [`async(m1)`\#0 + $"ident"_("m2")$], [$1.0 -> (1, y)$ (for each $y in {0, 1, 2}$)],
  )
]

Notice that in state $(0, 2)$ (which *is* reachable via `sync` choice `(0, 0, 0)` with probability $0.1$):
- `sync` is disabled because `m2`'s guard `y=0` is false, and
- `async(m1)` is disabled because `m1`'s guard `x=1` is false!
So $(0, 2)$ — and likewise $(0, 1)$ — are *reachable dead-end states*, handled in Phase 4!

= Phase 4: Reachability, Filtering, Valid Choices, and Dead-End Self-Loops

Phase 4 runs in two parts: `compute_reachable_and_filter_mdp` (#coderef("../src/reachability.rs", "src/reachability.rs:61-79")) followed by `SymbolicMDP::set_reachable_and_filter` (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:146-232")).

== Step 4.1: Project Out Nondeterminism and Run BFS

A state $s'$ is reachable in one step from $s$ iff *some* choice $a$ transitions from $s$ to $s'$ with positive probability. Therefore we project $A$ out *once* before BFS:
$
  R_(01)(s, s') = exists a. space [T(s, a, s') > 0]
$
(`dd::bdd_exists_abstract(trans_01, mdp.nd_var_set.get())`). Then `compute_reachable_bfs` (#coderef("../src/reachability.rs", "src/reachability.rs:10-42")) iterates the standard forward image fixpoint from $R^((0)) = "init"(s)$:
$
  R^((k+1))(s) = R^((k))(s) or [exists s_"curr". space (R^((k))(s_"curr") and R_(01)(s_"curr", s'))]_(s' |-> s)
$
until $R^((k+1)) = R^((k))$, yielding $"reachable"(s)$.

*Worked example:* From $"init" = {(0, 0)}$, iteration 1 reaches ${(0, 1), (0, 2), (1, 1), (1, 2)}$; iteration 2 adds nothing (note $(1, 0)$ is *unreachable*!). Thus $"reachable" = {(0, 0), (0, 1), (0, 2), (1, 1), (1, 2)}$ (5 states).

== Step 4.2: Filter Unreachable States and Derive $T_(01)$, $M(s, a)$

Inside `SymbolicMDP::set_reachable_and_filter` (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:157-171")):
$
                          T & <- T dot bb(1)["reachable"(s)], \
  T_(01)^("filt")(s, a, s') & = [T(s, a, s') > 0], \
           M^("filt")(s, a) & = exists s'. space T_(01)^("filt")(s, a, s').
$
Multiplying $T$ by $"reachable"(s)$ zeroes out unreachable state $(1, 0)$ (and any invalid bit patterns such as $y = 3$, since `y` is `[0..2]` encoded in 2 bits).

== Step 4.3: Detect Dead-End States and Add Canonical Self-Loops

A reachable state $s$ is a *dead-end* if no choice $a$ is enabled in $s$ (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:173-184")):
$
  "out"(s) = exists a. space M^("filt")(s, a), quad
  "dead"(s) = "reachable"(s) and not "out"(s).
$
If $"dead"(s) != "false"$, we bind dead-end self-loops to the *single canonical choice* $"nd_zero"(a) = "enc"_0(A)$ (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:186-220")):
$
    "dead_choices"(s, a) & = "dead"(s) and "nd_zero"(a), \
  "self_loops"(s, a, s') & = "dead_choices"(s, a) and bb(1)[s = s'],
$
and update all three cached DDs:
$
        T & <- T + bb(1)["self_loops"], \
   T_(01) & = T_(01)^("filt") or "self_loops", \
  M(s, a) & = M^("filt")(s, a) or "dead_choices"(s, a).
$

#callout("Why bind dead-end self-loops to nd_zero(a)?")[
  1. *No collision:* By definition of `"dead"(s)`, no choice $a$ was enabled at $s$, so $(s, "nd_zero")$ is guaranteed to be $0$ in $T$ before adding the self-loop.
  2. *No choice blowup:* Leaving $A$ unconstrained would add $2^(B_"nd")$ identical self-loop choices per dead-end state; pinning to `"nd_zero"(a)` adds *exactly 1* valid choice per dead-end state.
]

*Worked example:* States $(0, 1)$ and $(0, 2)$ are dead-ends, so each receives exactly 1 self-loop at `a = (0, 0, 0)` with probability $1.0$. Final counts:
- *Reachable states:* $5$ (`(0,0), (0,1), (0,2), (1,1), (1,2)`).
- *Valid choices $M(s, a)$:* $4 + 1 + 1 + 1 + 1 = 8$.
- *Transition minterms:* $(4 + 2 + 2 + 1) + 1 + 1 + 1 + 1 = 13$.

== Post-Construction Correctness Invariant

After Phase 4 finishes, `SymbolicMDP` satisfies one global symbolic invariant over the entire $(S, A)$ domain:
$
  forall (s, a) in S times A : quad sum_(s' in S') T(s, a, s') = bb(1)[M(s, a)]
  quad "and" quad
  forall s in "reachable" : exists a, space M(s, a) = "true".
$
Every integration test in #coderef("../tests/mdp_sym_constr_tests.rs", "tests/mdp_sym_constr_tests.rs:20-31") (`assert_valid_mdp_distributions`) checks this exact equation symbolically via `add_equal_sup_norm(add_sum_abstract(T, next_var_set), bdd_to_add(valid_choices), eps)`.

= End-to-End Code Reference Map

#table(
  columns: (1.2fr, 1.3fr, 1.5fr),
  inset: 6.5pt,
  stroke: 0.6pt + luma(190),
  fill: (x, y) => if y == 0 { luma(238) } else { none },
  [*Concept / Math Object*], [*File & Line*], [*Symbol / Function*],
  [MDP AST & `Command::labels`],
  [#coderef("../src/ast.rs", "src/ast.rs:6-31, 112-116")],
  [`MDPAst`, `Module`, `Command`],

  [Semantic analysis & `BasicModelInfo`],
  [#coderef("../src/analyze.rs", "src/analyze.rs:7-65, 947-1180")],
  [`analyse_mdp`, `BasicModelInfo`, `apply_module_renames`],

  [Binary cube $"enc"(bold(v), k)$ & $"enc"_0$],
  [#coderef("../src/dd_manager/dd.rs", "src/dd_manager/dd.rs:703-731")],
  [`dd::encode_index_bdd`, `dd::encode_zero_bdd`],

  [Shared state encoding & caches],
  [#coderef("../src/symbolic_state_space.rs", "src/symbolic_state_space.rs:16-260")],
  [`SymbolicStateSpace`, `allocate_state_vars`, `get_init_bdd`, `get_curr_next_identity_bdd`],

  [`SymbolicMDP` struct & dead-end filter],
  [#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:14-244")],
  [`SymbolicMDP`, `set_reachable_and_filter`, `valid_choice_count`],

  [Bit allocation ($A_"sel", A_"local", S, S'$)],
  [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:36-42, 369-443")],
  [`bits_needed`, `allocate_mdp_dd_vars`],

  [Local expression/command/module translation],
  [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:45-303")],
  [`translate_expr_in_state`, `translate_update`, `translate_command`, `translate_module`],

  [Action-group assembly & `build_symbolic_mdp`],
  [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:447-559")],
  [`build_mdp_action_group_trans`, `translate_mdp`, `build_symbolic_mdp`],

  [MDP BFS reachability ($exists a. space T_(01)$)],
  [#coderef("../src/reachability.rs", "src/reachability.rs:10-42, 61-79")],
  [`compute_reachable_bfs`, `compute_reachable_and_filter_mdp`],

  [CLI entry point for `--model-type mdp`],
  [#coderef("../src/main.rs", "src/main.rs:266-318")],
  [`main` (`ModelType::Mdp`)],

  [Symbolic MDP construction tests],
  [#coderef("../tests/mdp_sym_constr_tests.rs", "tests/mdp_sym_constr_tests.rs:1-297")],
  [`assert_valid_mdp_distributions`, Tier 1 & Tier 2 PRISM tests],
)
