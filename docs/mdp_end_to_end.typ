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
  breakable: false,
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
  #text(size: 18pt, weight: "bold")[End-to-End Symbolic MDP Model Checking in `prismulti`] \
  #v(0.3em)
  #text(size: 10.5pt, fill: luma(90))[
    Architecture, Semantics, Algorithms, Restrict Soundness, Worked Traces, and Verification Guide \
    Reference: Dave Parker, _Implementation of Symbolic Model Checking for Probabilistic Systems_ (PhD Thesis, Ch. 3--5)
  ]
]

#v(0.8em)

= Pipeline Overview

An end-to-end Markov Decision Process (MDP) verification run in `prismulti` starts from a PRISM `.prism` model file, an optional `.prop` property file, and optional CLI constant overrides (`--const`), and outputs exact or $epsilon$-converged optimal reachability/safety/next probabilities (`Pmin=?`, `Pmax=?`) at the model's unique initial state.

The pipeline is orchestrated by `main` (`ModelType::Mdp`) in #coderef("../src/main.rs", "src/main.rs:265-348") and passes through six sequential stages:

#align(center)[
  #table(
    columns: (auto, 1fr, auto),
    inset: 6.5pt,
    align: (center, left, left),
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*Stage*], [*Responsibility & Key Artifact*], [*Implementation*],
    [1. CLI],
    [Parse `--model-type mdp`, `--model`, `--prop-file`, `--props`, `--const`, `-v`; configure tracing.],
    [#coderef("../src/main.rs", "src/main.rs:15-175, 265-348")],

    [2. Parsing],
    [LALRPOP parses `.prism` into `MDPAst` and `.prop` into `(constants, Vec<MDPProperty>)`, desugaring `F`/`G`/`<k`.],
    [#coderef("../src/parser.rs", "src/parser.rs:20-43") \ #coderef(
        "../src/parser/parser.lalrpop",
        "parser.lalrpop:45-87, 219-269",
      )],

    [3. Analysis],
    [Expand renamed modules, resolve/fold constants, expand labels, type-check, and collect deterministic `MDPModelInfo`.],
    [#coderef("../src/analyze.rs", "src/analyze.rs:85-102, 985-1216")],

    [4. Symbolic Build],
    [Allocate DD vars $A_"sel" < A_"local" < (S, S')$, translate local modules, assemble 3D ADD $T(s, a, s')$ (no `unif`).],
    [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:373-559") \ #coderef(
        "./mdp_construction.typ",
        "docs/mdp_construction.typ",
      )],

    [5. Reachability],
    [Project $R_(01) = exists a. space T_(01)$, run forward BFS from $"init"(s)$, filter $T$, derive $T_(01)$ and $M(s, a)$, add `nd_zero` dead-end loops.],
    [#coderef("../src/reachability.rs", "src/reachability.rs:63-81") \ #coderef(
        "../src/symbolic_mdp.rs",
        "src/symbolic_mdp.rs:172-260",
      )],

    [6. Model Check],
    [Compute state-value ADD $V(s)$ for each selected `Pmin=?`/`Pmax=?` property via precomputation, Bellman backup, and value iteration; evaluate at `"init"(s)`.],
    [#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:1-811") \ #coderef(
        "../src/sym_check/mod.rs",
        "src/sym_check/mod.rs:1-73",
      )],
  )
]

= Stage 1 & 2: CLI Interface and Parsing

== Command-Line Entry Point

The binary accepts `--model-type mdp` alongside model, property, and parameter flags (#coderef("../src/main.rs", "src/main.rs:32-108")):

```bash
cargo run -- --model-type mdp \
  --model <model.prism> \
  [--prop-file <props.prop>] \
  [--props 1,2,3] \
  [--const NAME=VALUE,...] \
  [-v | --verbose]
```

- `--const` parses comma-separated `NAME=VALUE` overrides into `HashMap<String, String>`.
- `--props` accepts 1-based property indices in file order (validated against `ast.properties.len()`); if omitted, all parsed properties are checked.
- `-v` lowers the `tracing` subscriber threshold from `INFO` to `DEBUG`.

== LALRPOP Grammar and AST Desugaring

`parse_mdp` (#coderef("../src/parser.rs", "src/parser.rs:24-26")) and `parse_mdp_props` (#coderef("../src/parser.rs", "src/parser.rs:40-42")) wrap the generated LALRPOP parsers `MDPParser` and `MDPPropsParser`, converting byte-offset parse errors into `line`/`col` diagnostics.

The model AST is parameterized by model kind: `MDPAst = Ast<Mdp>` (#coderef("../src/ast.rs", "src/ast.rs:6-31")), embedding `BasicAst` (modules, constants, renamed modules, labels) via `Deref`/`DerefMut` plus `properties: Vec<MDPProperty>`. Constants and properties parsed from `--prop-file` are appended directly onto `ast.constants` and `ast.properties` before semantic analysis so property expressions and model commands share a single constant/label environment.

Supported MDP property forms (#coderef("../src/ast.rs", "src/ast.rs:197-220"), #coderef("../src/parser/parser.lalrpop", "parser.lalrpop:219-269")):
- *Queries:* `Pmax=? [psi]`, `Pmin=? [psi]` (and parsed `Rmax=? [psi]` / `Rmin=? [psi]`, which return `PropertyEvaluation::Unsupported` during checking).
- *Path formulas:* `X phi`, `phi1 U phi2`, `phi1 U<=k phi2`, `phi1 U<k phi2`, `phi1 R phi2`, `phi1 R<=k phi2`, `phi1 R<k phi2`, `F phi`, `F<=k phi`, `F<k phi`, `G phi`, `G<=k phi`, `G<k phi`.

The parser performs four canonical desugarings upfront:
1. `F phi` $arrow.r$ `true U phi` and `F<=k phi` $arrow.r$ `true U<=k phi`.
2. `G phi` $arrow.r$ `false R phi` and `G<=k phi` $arrow.r$ `false R<=k phi`.
3. Strict step bounds `< k` $arrow.r$ `<= (k - 1)` (folded to an integer during analysis; negative resulting bounds such as `< 0` are rejected).
4. Omitted variable initializers default to `false` for `bool` and `lo` for `[lo..hi]`.

= Stage 3: Semantic Analysis and Normalization

`analyse_mdp(&mut ast, &const_overrides)` (#coderef("../src/analyze.rs", "src/analyze.rs:85-102")) normalizes the AST in-place and returns `MDPModelInfo` (type alias of `BasicModelInfo`):

1. *Renamed-module expansion* (`expand_renamed_modules`, #coderef("../src/analyze.rs", "src/analyze.rs:728-777")):
  Each `module m2 = m1 [ x1=x2, a1=a2 ] endmodule` clones `m1` and *simultaneously* applies the rename map to local variable declarations, guard/update expressions, and explicit command action labels (`cmd.labels`). Simultaneous substitution ensures cyclic swaps like `[a=b, b=a]` work cleanly, while unlabeled commands (`labels == []`) remain unlabeled. Every local variable of the base module must be renamed to preserve disjoint ownership.
2. *Constant resolution and folding* (`apply_and_resolve_constants`, #coderef("../src/analyze.rs", "src/analyze.rs:783-817")):
  Merges CLI `--const` overrides with model and property `const` declarations, checks for missing/cyclic definitions and type mismatches, and folds all constant expressions in variable bounds, initializers, guards, update probabilities/assignments, labels, and properties into literals.
3. *Label expansion* (`analyze_labels` + `expand_label_refs_in_path_formula`, #coderef("../src/analyze.rs", "src/analyze.rs:496-511, 895-933")):
  Type-checks `label "name" = expr;` declarations (ensuring boolean type and no primed variables) and substitutes every `LabelRef` inside properties with its folded state expression.
4. *Validation and metadata extraction* (`analyse_basic_model`, #coderef("../src/analyze.rs", "src/analyze.rs:985-1216")):
  Verifies every command has at most one label (`cmd.labels.len() <= 1`), every variable belongs to a unique module, `lo <= init <= hi`, guards are `bool`, probabilities are numeric, and temporal bounds fold to non-negative integers. Populates `BasicModelInfo`:
  - `module_names`: all modules in declaration order.
  - `explicit_actions`: distinct explicit action labels in deterministic first-appearance order.
  - `modules_of_act[a]`: participating module set $overline(M)_a$ in declaration order.
  - `act_cmd_counts[a][m]`: count $|C_(m, a)|$ of $a$-commands in module $m$.
  - `async_cmd_counts[m]`: count $|C_(m, tau)|$ of unlabeled `[]` commands in module $m$.
  - `var_bounds[v]`: folded integer bounds $(l_v, h_v)$ (`(0, 1)` for `bool`).

#callout("Domain Restriction on NaN / ±Inf", accent: rgb("#b45309"), fill: rgb("#fffbeb"))[
  Because expression translation evaluates over the full DD bit-vector domain *before* reachability filtering and `dd::add_divide` uses unguarded IEEE-754 `f64` division, arithmetic expressions must not produce `NaN` or `±Inf` for *any* state-variable bit pattern (even unreachable or out-of-range bit encodings).
]

= Stage 4 & 5: Symbolic Representation, Construction, and Reachability

For the full mathematical derivation and worked construction walkthrough, see the companion document #coderef("./mdp_construction.typ", "docs/mdp_construction.typ"). Below is the exact contract that Stage 6 relies on.

== Core Decision Diagrams in `SymbolicMDP`

`build_symbolic_mdp(ast, info)` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:552-559")) builds a `SymbolicMDP` (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:16-48")) embedding `SymbolicStateSpace` (#coderef("../src/symbolic_state_space.rs", "src/symbolic_state_space.rs:18-55")) via `Deref`/`DerefMut`. It maintains three core DDs over $(S, A, S')$:
$
                 T & : S times A times S' -> [0, 1]      & quad & "(3D transition ADD)" \
  T_(01)(s, a, s') & = [T(s, a, s') > 0]                 & quad & "(0--1 transition support BDD)" \
           M(s, a) & = exists s'. space T_(01)(s, a, s') & quad & "(valid state--choice BDD)"
$
alongside cached state-space BDDs `"init"(s)`, `"reachable"(s)` (hereafter $S_R$), and `curr_next_identity(s, s')`.

== Three-Layer DD Variable Ordering

Following Parker Ch. 4.2.2, `allocate_mdp_dd_vars` (#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:373-443")) allocates Sylvan variables strictly top-to-bottom:
1. *$A_"sel"$ (`nd_sel_0 ..`)*: $B_"sel" = "bits"(K + U)$ bits selecting among the $K = |"explicit_actions"|$ explicit actions and $U = |"async_modules"|$ modules with unlabeled commands.
2. *$A_"local"$ (`nd_loc_0 ..`)*: shared local-choice bit pool of width
  $
    B_"local" = max(max_(m in "async") "bits"(|C_(m, tau)|), quad max_(a in "Act") sum_(m in overline(M)_a) "bits"(|C_(m, a)|)),
  $
  where $"bits"(n) = 0$ for $n <= 1$ and $ceil(log_2 n)$ for $n >= 2$.
3. *Interleaved state bits $(s_0, s'_0, s_1, s'_1, dots)$*: allocated below $A = (A_"sel", A_"local")$ by `SymbolicStateSpace::allocate_state_vars`.

Placing $A$ above $(S, S')$ keeps each choice's sub-ADD compact, localizes `max`/`min` abstraction over $A$ to the top $B_"nd" = B_"sel" + B_"local"$ levels, and lets `curr_to_next_map` swap $S <-> S'$ without touching $A$.

== Compositional Assembly, Reachability, and Dead-End Self-Loops

Each module is translated locally into stutter identity $"ident"_m$ and guarded command ADDs $T_c (s, s'_m)$. For each action group $g in {0, dots, K+U-1}$ (`build_mdp_action_group_trans`, #coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:446-496")):
- Participating modules receive *pairwise disjoint* slices of $A_"local"$ (yielding the exact Cartesian product of enabled commands and independent product of probabilities), while non-participating modules multiply by $"ident"_m$.
- Unused bits of $A_"local"$ are pinned to `0` (`encode_zero_bdd`), avoiding phantom choice duplicates.
- Unlike `translate_dtmc`, `translate_mdp` *never* divides by row sums (`dd::unif`), because competing choices occupy distinct $a$-vectors.

Reachability (`compute_reachable_and_filter_mdp`, #coderef("../src/reachability.rs", "src/reachability.rs:63-81")) projects out $A$ once ($R_(01)(s, s') = exists a. space [T(s, a, s') > 0]$), runs forward BFS from $"init"(s)$ to compute $S_R$, and hands $S_R$ to `SymbolicMDP::set_reachable_and_filter` (#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:172-260")), which:
1. Masks $T <- T dot bb(1)[S_R (s)]$, builds $T_(01)$ and $M(s, a)$.
2. Detects reachable dead-ends $"dead"(s) = S_R (s) and not exists a. space M(s, a)$.
3. Adds exactly one probability-1 self-loop at the canonical choice $"nd_zero"(a) = "enc"_0(A)$ for each dead-end state.

After Stage 5, `SymbolicMDP` satisfies the *global stochasticity invariant* checked by every construction test:
$
  forall (s, a) in S times A : quad sum_(s' in S') T(s, a, s') = bb(1)[M(s, a)]
  quad "and" quad
  forall s in S_R : exists a, space M(s, a) = "true".
$

= Stage 6: Symbolic MDP Model Checking

Symbolic checking lives in #coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:1-811") and implements Parker's thesis (Ch. 5, Sections 5.1--5.3) paired with Coudert--Madre `(MT)BDD` `restrict` minimization (#coderef("./dd_restrict.md", "docs/dd_restrict.md")).

Every state formula $phi$ is converted to a reachable current-state BDD via `state_formula_to_bdd` (#coderef("../src/sym_check/mod.rs", "src/sym_check/mod.rs:36-46")):
$
  "sat"(phi) = [text("translate")(phi) > 0] and S_R (s).
$

== Resolving Nondeterminism (`resolve_nd_choice`)

Given a state--choice value ADD $W(s, a) = sum_(s') T_"act" (s, a, s') dot V(s')$, a valid-choice mask $M_"act" (s, a) subset.eq M(s, a)$, and an active state set $S_"act" (s)$ (such that $M_"act" (s, a) => S_"act" (s)$ and every $s in S_"act"$ has at least one choice in $M_"act"$), `resolve_nd_choice` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:57-84")) computes:
$
  "opt"_("dir") (W)(s) = cases(
    max_(a : (s, a) in M_"act") W(s, a) & "if dir = Max and" s in S_"act",
    min_(a : (s, a) in M_"act") W(s, a) & "if dir = Min and" s in S_"act",
    0.0 & "if" s in.not S_"act".
  )
$

It is implemented in Sylvan as:
- *Degenerate case ($B_"nd" = 0$):* No choice bits exist; return `add_mask(W, S_act)` directly.
- *`OptDir::Max`:* Mask `W` to $M_"act"$ (`add_mask` sets invalid $(s, a)$ to `0.0`), then apply `add_max_abstract(..., nd_var_set)`. Because every probability is $>= 0$ and every $s in S_"act"$ has at least one valid choice, invalid `0.0` entries can never win the maximum, and states outside $S_"act"$ automatically evaluate to `0.0`.
- *`OptDir::Min`:* Replace invalid $(s, a) in.not M_"act"$ with the finite sentinel `2.0` via `add_ite(M_act, W, 2.0)`, apply `add_min_abstract(..., nd_var_set)`, and mask the result to $S_"act"$ via `add_mask(..., S_act)` (turning sentinel `2.0` on inactive states back into `0.0`).

#callout("Why sentinel 2.0 instead of +∞ or 0.0?")[
  1. Using `0.0` for invalid choices would let `add_min_abstract` spuriously pick `0.0` at every state with unused $a$-encodings.
  2. Every valid probability lies in $[0.0, 1.0]$, so `2.0` strictly exceeds every valid value while remaining finite IEEE-754 (avoiding `Inf - Inf = NaN` hazards in downstream DD ops such as `add_equal_sup_norm`).
  3. Both `Max` (`add_mask`) and `Min` (`add_ite`) overwrite every entry outside $M_"act"$, which simultaneously performs the fix-up needed when $T_"act"$ has been minimized with `add_restrict(..., M_act)`!
]

== Soundness of `(MT)BDD` `restrict` Inside Bellman Loops

Before entering any bounded-until or value-iteration loop over active state set $S_?$ with valid choices $M_? (s, a) = S_? (s) and M(s, a)$, `build_restricted_question_matrix` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:121-145")) pre-minimizes the transition ADD once:
$
  T_? (s, a, s') & = bb(1)[S_? (s)] dot T(s, a, s'), \
             T_? & <- "add_restrict"(T_?, space (S_"yes" or S_?)[S |-> S']), \
             T_? & <- "add_restrict"(T_?, space M_?).
$

Why both restrictions are *exact*:
1. *Next-state restriction on $(S_"yes" or S_?)'$:* At every iteration, the vector $V(s)$ is identically `0.0` outside $S_"yes" union S_?$, so $V(s') = 0$ outside $(S_"yes" or S_?)'$. Any don't-care values introduced by `add_restrict` outside $(S_"yes" or S_?)'$ are multiplied by `0.0` inside `add_matrix_multiply` --- *zero fix-up needed*.
2. *State--choice restriction on $M_? (s, a)$:* Don't-care values introduced outside $M_?$ propagate into $W(s, a)$ only for $(s, a) in.not M_?$, which `resolve_nd_choice` immediately discards (via `add_mask(..., M_?)` for `Max` and `add_ite(M_?, W, 2.0)` for `Min`).

== Next Operator (`Popt=? [X phi]`)

`check_next_probability_add` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:87-111")) computes the one-step Bellman backup in a single pass:
$
  W(s, a) = sum_(s') T(s, a, s') dot bb(1)["sat"(phi)(s')],
  quad
  V(s) = "opt"_("dir") (W)(s) quad "over" M(s, a), S_R (s).
$

== Bounded Until (`Popt=? [phi1 U<=k phi2]`)

Let $S_"yes" = "sat"(phi_2)$ and $S_? = "sat"(phi_1) and not S_"yes"$. Notice $S_? subset.eq S_R$ because `state_formula_to_bdd` already intersects with $S_R$.

`check_bounded_until_probability_add` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:148-218")):
- Short-circuits immediately to $I_(S_"yes")$ if $k = 0$ or $S_? = emptyset$.
- Otherwise builds $M_? = S_? and M$ and the restricted matrix $T_?$, then runs $k$ Bellman backups starting from $V^((0)) = I_(S_"yes")$:
$
  V^((i))(s) = I_(S_"yes") (s) + "opt"_("dir") (sum_(s') T_? (s, a, s') dot V^((i-1))(s'))(s),
  quad i = 1, dots, k.
$

== Unbounded Until (`Popt=? [phi1 U phi2]`)

`check_unbounded_until_probability_add` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:626-663")) decomposes the reachable state space into three disjoint regions:
$
  S_R = S_"no" union.sq S_"yes" union.sq S_?,
  quad S_? = S_R without (S_"no" union S_"yes"),
$
where $S_"no"$ has exact probability $0$ and $S_"yes"$ has exact probability $1$ under the requested optimization direction:

#align(center)[
  #table(
    columns: (auto, auto, auto, 1fr),
    inset: 6.5pt,
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*Direction*], [*$S_"no"$ (Prob = 0)*], [*$S_"yes"$ (Prob = 1)*], [*Meaning*],
    [`Pmin`], [`prob0_e`], [`prob1_a`], [Prob 0 under *some* adversary; prob 1 under *all* adversaries.],
    [`Pmax`], [`prob0_a`], [`prob1_e`], [Prob 0 under *all* adversaries; prob 1 under *some* adversary.],
  )
]

=== Qualitative Precomputation Algorithms (Parker Ch. 5.3)

Let $Phi_1 = "sat"(phi_1)$, $Phi_2 = "sat"(phi_2)$, and $R_(01)(s, s') = exists a. space T_(01)(s, a, s')$. Every fixpoint below pre-minimizes its transition BDD with `bdd_restrict` on its exact invariant care sets:

1. *`prob0_a` ($S_"no"$ for `Pmax`, #coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:222-277")):*
  Computes states that can reach $Phi_2$ with *positive* probability under *some* adversary via a least fixpoint over the $A$-projected graph $R_(01)$ (restricted to $(Phi_1 or Phi_2)'$ and $S_"care" = Phi_1 and not Phi_2$):
  $
    R^((0)) = Phi_2, quad
    R^((k+1)) = R^((k)) or (S_"care" and exists s'. space (R_(01)(s, s') and R^((k))(s'))).
  $
  At convergence, $S_"no" = S_R and not R^((*))$.

2. *`prob0_e` ($S_"no"$ for `Pmin`, #coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:281-358")):*
  Computes states where *every* valid choice has at least one successor that eventually forces reaching $Phi_2$. Using universal-quantifier elimination $forall a. space (M => G) equiv not exists a. space (M and not G)$, with $M$ restricted to $S_"care" = Phi_1 and not Phi_2$ and $T_(01)$ restricted to $(Phi_1 or Phi_2)'$ and $S_"care" and M$:
  $
    G^((k))(s, a) & = exists s'. space (T_(01)(s, a, s') and R^((k))(s')), \
     R^((k+1))(s) & = R^((k))(s) or (S_"care" (s) and not exists a. space (M(s, a) and not G^((k))(s, a))),
  $
  starting from $R^((0)) = Phi_2$. At convergence, $S_"no" = S_R and not R^((*))$.

3. *`prob1_a` ($S_"yes"$ for `Pmin`, #coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:362-424")):*
  Given $S_"no" = text("prob0_e")(Phi_1, Phi_2)$, a state fails to achieve probability 1 under all adversaries iff some adversary can reach $S_"no"$ while staying in $Phi_1 and not Phi_2$. With $S_"care" = Phi_1 and not Phi_2 and not S_"no"$ and $R_(01)$ projected once over $A$:
  $
    B^((0)) = S_"no", quad
    B^((k+1)) = B^((k)) or (S_"care" and exists s'. space (R_(01)(s, s') and B^((k))(s'))).
  $
  At convergence, $S_"yes" = S_R and not B^((*))$ (short-circuiting immediately to $S_R$ if $S_"no" = emptyset$).

4. *`prob1_e` ($S_"yes"$ for `Pmax`, #coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:428-557")):*
  Given $S_"no" = text("prob0_a")(Phi_1, Phi_2)$, computes the largest set $U subset.eq S_R without S_"no"$ from which an adversary can reach $Phi_2$ while *never leaving $U$* via Parker's nested greatest/least fixpoint:
  - Initialize $U <- S_R and not S_"no"$.
  - *Outer greatest fixpoint:*
    - Compute *safe choices* whose every reachable successor stays in $U$:
      $
        "unsafe"(s, a) & = exists s'. space (T_(01)(s, a, s') and (S_R and not U)(s')), \
          "safe"(s, a) & = M(s, a) and not "unsafe"(s, a).
      $
    - Project out $A$ *once per outer iteration*: $R_"safe" (s, s') = exists a. space (T_(01)(s, a, s') and "safe"(s, a))$, then `bdd_restrict` $R_"safe"$ to $(Phi_2 or (U and Phi_1 and not Phi_2))'$ and $U and Phi_1 and not Phi_2$.
    - *Inner least fixpoint:* Compute $V = mu V. space Phi_2 or ((U and Phi_1 and not Phi_2) and exists s'. space (R_"safe" (s, s') and V(s')))$.
    - If $V = U$, stop and return $S_"yes" = U$; otherwise set $U <- V$ and repeat.

#callout("Why Precomputation Matters Beyond Speed")[
  1. *Zero-iteration exactness:* Qualitative properties (like liveness `Pmin=? [F "finished"] = 1` on `consensus_coin2`, `phil_nofair3`, `leader_async3`, `firewire_abst`) satisfy $S_? = emptyset$ and finish in *0 value-iteration steps* with exact values `0.0` or `1.0`.
  2. *End-component soundness for `Pmin`:* Standard value iteration starting from $I_(S_"yes")$ converges to the *least* fixpoint of the Bellman operator. Computing $S_"no"$ and $S_"yes"$ upfront eliminates zero-probability maximal end components (MECs) and guarantees value iteration on $S_?$ converges monotonically from below to the unique optimal probabilities for both `Pmin` and `Pmax` (Parker Ch. 5.3).
]

=== Value Iteration on $S_?$ (`solve_value_iteration`)

`solve_value_iteration` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:560-623")) starts from $V^((0)) = I_(S_"yes")$. If $S_? = emptyset$, it returns $I_(S_"yes")$ immediately (0 iterations). Otherwise it builds $M_? = S_? and M$ and restricted $T_?$, and iterates:
$
  V^((k+1))(s) = I_(S_"yes") (s) + "opt"_("dir") (sum_(s') T_? (s, a, s') dot V^((k))(s'))(s)
$
until `dd::add_equal_sup_norm(V^(k), V^(k+1), dd::epsilon())` holds, where `EPS = 1e-10` (#coderef("../src/dd_manager.rs", "src/dd_manager.rs:21")).

== Release & Globally via Min/Max Duality

Both bounded (`R<=k`, `G<=k`) and unbounded (`R`, `G`) release properties reduce directly to until by flipping the optimization direction (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:666-706")):
$
         P_"opt" [phi_1 space R space phi_2] & = 1 - P_(overline("opt")) [not phi_1 space U space not phi_2], \
  P_"opt" [phi_1 space R_(<= k) space phi_2] & = 1 - P_(overline("opt")) [not phi_1 space U_(<= k) space not phi_2],
$
where $overline("Max") = "Min"$ and $overline("Min") = "Max"$. For example, `Pmin=? [G !acc]` desugars to `Pmin=? [false R !acc]` and evaluates as `1 - Pmax=? [true U !!acc]`.

== Initial-State Evaluation

`evaluate_mdp_property_at_initial_state` (#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:709-811")) dispatches on `MDPProperty` and `PathFormula`, obtains the probability ADD $V(s)$, and evaluates it at the unique initial state via `evaluate_add_in_initial_state` (#coderef("../src/sym_check/mod.rs", "src/sym_check/mod.rs:48-58")):
1. `dd::extract_leftmost_path_from_bdd(&state.mgr, init)` extracts the unique bit assignment for `"init"(s)` (correctly handling complemented BDD edges).
2. `dd::add_eval_value(&state.mgr, V, &inputs)` walks the ADD top-down along that assignment to read the terminal `f64`.

Reward queries (`Rmax=?`, `Rmin=?`) return `Ok(PropertyEvaluation::Unsupported("Reward properties are not supported yet"))`.

= Worked End-to-End Traces

== Trace 1: Branching Choice & Bounded/Unbounded Until (`tests/mdp/pctl_until.prism`)

Model: 5 states $s in [0..4]$, initial state $s = 0$, 6 unlabeled commands in one module `M`:
- $s = 0 -> 1 : (s' = 1)$
- $s = 1 -> 0.6 : (s' = 2) + 0.4 : (s' = 3)$ (choice 1)
- $s = 1 -> 0.2 : (s' = 2) + 0.8 : (s' = 4)$ (choice 2)
- absorbing self-loops at $s = 2, 3, 4$; labels `"phi" = s=0 | s=1 | s=3`, `"target" = s=2`.

Walking `Pmax=? ["phi" U "target"]` and `Pmin=? ["phi" U "target"]`:
1. *Parsing & Analysis:* Expands `"phi"` and `"target"`; $K = 0, U = 1, |C_("M", tau)| = 6$.
2. *DD Allocation:* $B_"sel" = "bits"(1) = 0$, $B_"local" = "bits"(6) = 3$ (`[0, 1, 2]`), state variable `s` gets `curr = [3, 5, 7]`, `next = [4, 6, 8]`.
3. *Reachability:* 3 BFS iterations find all 5 states reachable, 6 valid choices, 8 transition minterms, 0 dead-ends.
4. *Precomputation:*
  - For `Pmax`: `prob0_a` finds $S_"no" = {3, 4}$; `prob1_e` finds $S_"yes" = {2}$; so $S_? = {0, 1}$.
  - For `Pmin`: `prob0_e` finds $S_"no" = {3, 4}$ (at $s = 1$, *both* choices reach $s = 2$ with positive prob); `prob1_a` finds $S_"yes" = {2}$; so $S_? = {0, 1}$.
5. *Value Iteration (3 iterations):*
  - Iteration 1: $V(1) = max(0.6, 0.2) = 0.6$ (`Pmax`) or $min(0.6, 0.2) = 0.2$ (`Pmin`); $V(0) = 0$.
  - Iteration 2: $V(0) = 1.0 dot V(1) = 0.6$ (`Pmax`) or $0.2$ (`Pmin`).
  - Iteration 3: $norm(V^((3)) - V^((2)))_infinity = 0 <= 10^(-10)$ -> converged!
6. *Initial-State Eval:* Reads $V(s = 0) = 0.6$ (`Pmax`) and $0.2$ (`Pmin`).
  Similarly, bounded until `U<=1` yields `0.0` (needs 2 steps from $s=0$ to $s=2$), while `U<=2` yields `0.6` / `0.2`.

== Trace 2: Maximal End Component & Value Iteration (`tests/mdp/mdp_ii_accuracy.prism`)

Model: $s in [0..4]$ (`init 0`), commands:
- `[a] s=0 -> 0.5:(s'=1) + 0.5:(s'=2)`
- `[b] s=0 -> (s'=3)` and `[c] s=3 -> (s'=0)` (forming end component ${0, 3}$!)
- `[] s=2 -> 0.9:(s'=0) + 0.1:(s'=4)`; absorbing self-loops at $s = 1, 4$.

Query: `Pmax=? [F s=1]`.
- *Analytical solution:* At $s = 0$, choosing `[b]` loops inside ${0, 3}$ forever ($0$), whereas choosing `[a]` yields $x_0 = 0.5(1) + 0.5(0.9 x_0) = 0.5 + 0.45 x_0 => 0.55 x_0 = 0.5 => x_0 = 10/11 approx 0.90909090909$.
- *In `prismulti`:* `prob0_a` yields $S_"no" = {4}$, `prob1_e` yields $S_"yes" = {1}$, leaving $S_? = {0, 2, 3}$. Value iteration starts from $I_({1})$, cleanly picks `[a]` over `[b]` at $s = 0$, and converges in 57 iterations to `0.9090909090111519` (within $10^(-10)$ of $10/11$).

= Sylvan Root Protection & Concurrency Safety

Sylvan uses parallel Lace workers and mark-and-sweep GC. All MDP code obeys three strict invariants (detailed in #coderef("./dd_usage.md", "docs/dd_usage.md")):
1. *Call-boundary liveness:* Callers protect arguments before calling `dd::*` and immediately root returned nodes; callees protect only internal temporaries.
2. *Zero loop-body root churn:* Every fixpoint and Bellman loop in `src/sym_check/mdp.rs` predeclares reusable `protected_bdd!` / `protected_add!` stack slots *before* the loop and updates them with `.replace(...)` / `.set(...)`.
3. *Deterministic drop order:* In `SymbolicMDP` and `SymbolicStateSpace`, `state` / `mgr` is declared as the *last* struct field so all `Protected*Slot` roots unprotect while `DDManager` still holds `sylvan_api_mutex`.

= Manual End-to-End Verification Playbook

Run the following commands (using `cargo run -- ...` or `./target/release/prismulti ...`) to manually verify every layer of the MDP stack against hand-computed and official PRISM benchmark values:

#align(center)[
  #set text(size: 9pt)
  #set par(justify: false)
  #table(
    columns: (1.05fr, 1.35fr, 1.4fr),
    inset: 6pt,
    align: left,
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*Model & Flags*], [*Features Exercised*], [*Expected Output*],
    [`pctl_until.prism` \ `pctl_until.prop`],
    [`Pmax`/`Pmin` unbounded & bounded until (`U`, `U<=k`, `U<k`), labels.],
    [5 states, 6 choices, 8 minterms. Props 1--8: `0.6`, `0.2`, `0`, `0`, `0`, `0.6`, `0.2`, `0`.],

    [`robot.prism` \ `robot.prop -v`],
    [5 explicit actions (`sel [0,1,2]`, `local [3,4]`), label `"goal1"`, verbose debug logs.],
    [6 states, 10 choices, 16 minterms. `Pmax F s=5 = 0.5` (26 VI iters).],

    [`mdp_ii_accuracy.prism` \ `mdp_ii_accuracy.prop`],
    [Maximal end component ${0, 3}$ + value-iteration accuracy.],
    [5 states, 6 choices, 8 minterms. `Pmax F s=1` $approx$ `0.9090909090` ($10/11$, 57 iters).],

    [`safety_fig9.prism` \ `safety_fig9.prop`],
    [2-module CSP sync (`M1` + DFA `A_A_err`), `Pmin G !acc` release duality.],
    [6 states, 6 choices, 7 minterms. `Pmax F q=2 = 0.2`, `Pmin G !(q=2) = 0.8`.],

    [`simple_mdp.prism` \ `simple_mdp.prop` \ `--props 1,6,10,11,12,25,26`],
    [12 async commands, `--props` filtering, `F<=k`, `G<=k`, `G<k`, `U`.],
    [10 states, 15 choices, 20 minterms. Results: `0.1`, `0.4`, `0.1`, `0.9`, `1`, `0.9`, `0.3`.],

    [`consensus_coin2.prism` \ `consensus_coin.prop` \ `--const K=2,k=30`],
    [Official PRISM multi-module benchmark, renamed modules, `--const`, 0-iter `Prob1A`, deep VI.],
    [272 states, 400 choices, 492 minterms. Props: `1` (0 iters), `0.3828125` ($49/128$), `0.3828125`, `0.1083333` ($13/120$), `0.21875`, `0.453125`.],

    [`phil_nofair3.prism` \ `phil_nofair.prop` \ `--const K=10`],
    [3 renamed modules, 956 states / 2694 choices / 3048 transitions, 0-iter `Prob1A` & `Prob1E`.],
    [Props 1--4: `1` (0 iters), `1` (0 iters), `0`, `1`.],
  )
]

Automated regression coverage is organized by pipeline stage:
- `cargo test --test mdp_parser_tests` --- grammar & property parsing (Tier 1 & Tier 2 PRISM benchmarks).
- `cargo test --test mdp_analyze_tests` --- renamed-module action renaming, local nondeterminism, validation errors.
- `cargo test --test mdp_sym_constr_tests` --- DD layout, Cartesian products, dead-end self-loops, row-sum stochasticity invariant, PRISM state/choice/transition counts.
- `cargo test --test mdp_sym_check_tests` --- `Next`, bounded/unbounded `Until`/`Release`/`F`/`G`, end components, zero-ND-bit edge cases, reward unsupported handling, and Tier 2 PRISM benchmarks.

= End-to-End Code Reference Map

#block[
  #set text(size: 8.8pt)
  #set par(justify: false)
  #table(
    columns: (1.0fr, 1.4fr, 1.6fr),
    inset: 6pt,
    align: left,
    stroke: 0.6pt + luma(190),
    fill: (x, y) => if y == 0 { luma(238) } else { none },
    [*Stage / Concept*], [*File & Line*], [*Key Symbols*],
    [CLI MDP orchestration], [#coderef("../src/main.rs", "src/main.rs:265-348")], [`ModelType::Mdp`, `Args`, `main`],

    [MDP & property parsers],
    [#coderef("../src/parser.rs", "src/parser.rs:20-43")],
    [`parse_mdp`, `parse_mdp_props`, `ParsedMDPProps`],

    [MDP AST & properties],
    [#coderef("../src/ast.rs", "src/ast.rs:24-31, 197-220")],
    [`Mdp`, `MDPAst`, `MDPProperty`, `PathFormula`],

    [Semantic analysis & info],
    [#coderef("../src/analyze.rs", "src/analyze.rs:8-102, 728-777, 985-1216")],
    [`analyse_mdp`, `BasicModelInfo`, `expand_renamed_modules`],

    [Symbolic state space],
    [#coderef("../src/symbolic_state_space.rs", "src/symbolic_state_space.rs:18-317")],
    [`SymbolicStateSpace`, `allocate_state_vars`, `get_init_bdd`],

    [`SymbolicMDP` & filtering],
    [#coderef("../src/symbolic_mdp.rs", "src/symbolic_mdp.rs:16-280")],
    [`SymbolicMDP`, `set_reachable_and_filter`, `valid_choice_count`],

    [3D MDP DD construction],
    [#coderef("../src/constr_symbolic.rs", "src/constr_symbolic.rs:373-559")],
    [`allocate_mdp_dd_vars`, `build_mdp_action_group_trans`, `build_symbolic_mdp`],

    [MDP reachability BFS],
    [#coderef("../src/reachability.rs", "src/reachability.rs:10-44, 63-81")],
    [`compute_reachable_bfs`, `compute_reachable_and_filter_mdp`],

    [Nondeterminism & restrict],
    [#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:57-145")],
    [`resolve_nd_choice`, `build_restricted_question_matrix`],

    [Precomputations (`Prob0`/`1`)],
    [#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:222-557")],
    [`prob0_a`, `prob0_e`, `prob1_a`, `prob1_e`],

    [Bellman VI & operators],
    [#coderef("../src/sym_check/mdp.rs", "src/sym_check/mdp.rs:87-218, 560-811")],
    [`solve_value_iteration`, `evaluate_mdp_property_at_initial_state`],

    [Shared checker utilities],
    [#coderef("../src/sym_check/mod.rs", "src/sym_check/mod.rs:30-73")],
    [`PropertyEvaluation`, `state_formula_to_bdd`, `evaluate_add_in_initial_state`],
  )
]
