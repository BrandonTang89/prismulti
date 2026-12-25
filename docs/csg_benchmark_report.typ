#set page(
  paper: "a4",
  margin: (x: 1.7cm, y: 1.9cm),
  footer: context [
    #set text(size: 8.5pt, fill: luma(110))
    #h(1fr)
    CSG Benchmark Analysis: `prismulti` (Rust) vs. PRISM-games (Java)
    #h(1fr)
    Page #counter(page).display("1 / 1", both: true)
  ],
)
#set text(font: "New Computer Modern", size: 9.8pt)
#set par(justify: true, leading: 0.58em)
#set heading(numbering: "1.1.")
#show heading.where(level: 1): it => {
  v(0.55em)
  set text(size: 12.5pt, weight: "bold", fill: rgb("#0f172a"))
  it
  v(0.18em)
}
#show heading.where(level: 2): it => {
  v(0.42em)
  set text(size: 10.6pt, weight: "bold", fill: rgb("#1e3a8a"))
  it
  v(0.12em)
}
#show link: set text(fill: rgb("#1d4ed8"))
#show raw.where(block: false): it => box(
  fill: luma(242),
  inset: (x: 2.2pt, y: 0.8pt),
  outset: (y: 0.8pt),
  radius: 2pt,
  it,
)
#show raw.where(block: true): it => block(
  width: 100%,
  breakable: false,
  fill: luma(246),
  stroke: (left: 2.5pt + rgb("#475569")),
  inset: 8pt,
  radius: 3pt,
  it,
)

#let accent-blue = rgb("#1d4ed8")
#let accent-teal = rgb("#0f766e")
#let accent-amber = rgb("#b45309")
#let accent-rose = rgb("#be123c")
#let slate-dark = rgb("#334155")

#let callout(title, accent: accent-blue, fill: rgb("#eff6ff"), body) = block(
  width: 100%,
  breakable: false,
  fill: fill,
  stroke: (left: 3pt + accent),
  inset: 9pt,
  radius: 3pt,
  [
    #text(weight: "bold", fill: accent)[#title] \
    #v(0.18em)
    #body
  ],
)

#let kpi(value, label, sub, accent: accent-blue) = box(
  width: 100%,
  fill: rgb("#f8fafc"),
  stroke: (top: 2.2pt + accent, rest: 0.5pt + luma(215)),
  inset: (x: 6pt, y: 6.5pt),
  radius: 3pt,
  [
    #align(center)[
      #text(size: 13.5pt, weight: "bold", fill: accent)[#value] \
      #v(0.08em)
      #text(size: 8.3pt, weight: "bold", fill: rgb("#0f172a"))[#label] \
      #text(size: 7.3pt, fill: luma(100))[#sub]
    ]
  ],
)

#let fmt2(x) = {
  let r = int(calc.round(x * 100))
  let whole = calc.quo(r, 100)
  let frac = calc.rem(r, 100)
  str(whole) + "." + if frac < 10 { "0" + str(frac) } else { str(frac) }
}

#let bar-row(label, v1, v2, max-val, c1: rgb("#93c5fd"), c2: accent-blue) = {
  let w1 = calc.min(100%, (v1 / max-val) * 100%)
  let w2 = calc.min(100%, (v2 / max-val) * 100%)
  grid(
    columns: (4.4cm, 1fr, 2.35cm),
    column-gutter: 6pt,
    align: (right + horizon, left + horizon, left + horizon),
    [#text(size: 7.6pt)[#label]],
    [
      #stack(
        dir: ttb,
        spacing: 1.4pt,
        box(width: 100%, height: 4.2pt, fill: luma(242), radius: 1pt)[
          #box(width: w2, height: 4.2pt, fill: c2, radius: 1pt)
        ],
        box(width: 100%, height: 3.2pt, fill: luma(245), radius: 1pt)[
          #box(width: w1, height: 3.2pt, fill: c1, radius: 1pt)
        ],
      )
    ],
    [#text(size: 7.5pt)[#text(weight: "bold", fill: c2)[#fmt2(v2)×] / #text(fill: slate-dark)[#fmt2(v1)×]]],
  )
}

// Title Block
#align(center)[
  #text(size: 16pt, weight: "bold", fill: rgb("#0f172a"))[
    Empirical Evaluation of Symbolic CSG Model Checking
  ] \
  #v(0.18em)
  #text(size: 12.5pt, weight: "bold", fill: slate-dark)[
    `prismulti` (Rust / Sylvan / Lace) vs. PRISM-games (Java / CUDD)
  ]
  #v(0.32em)
  #text(size: 9.2pt, fill: luma(90))[
    Replicating Brandon Tang's Thesis Benchmarks (Tables 6.2 & 6.4) on Apple Silicon \
    Source data: `target/csg_benchmarks/comparison.md` and raw CSV traces (3 runs per configuration, $epsilon = 10^(-6)$)
  ]
]

#v(0.65em)

// KPI Strip
#grid(
  columns: (1fr, 1fr, 1fr, 1fr),
  column-gutter: 8pt,
  kpi("6.77×", "vs. PRISM MTBDD", "19/19 check wins (2.6×–14.0×)", accent: accent-blue),
  kpi("23.18×", "vs. Exp w Cache", "19/19 check wins (2.6×–305×)", accent: accent-teal),
  kpi("3.48×", "Construction (1T)", "2.88× MT · up to 94.2× on IDS", accent: rgb("#4338ca")),
  kpi("3.59×–6.64×", "Lower Peak RSS", "18/19 check · 17/17 constr wins", accent: accent-amber),
)

#v(0.55em)

#callout(
  "Executive Summary",
  accent: accent-blue,
  fill: rgb("#eff6ff"),
)[
  Across all *19 LP-based CSG model-checking benchmarks* (probabilities and expected rewards) and *17 symbolic model-construction benchmarks* from Brandon Tang's thesis, the Rust implementation (`prismulti`, built on Sylvan, Lace, and pure-Rust `microlp`) *strictly outperforms* both Java PRISM-games engines (`MTBDD` and `Exp w Cache`) on every model-checking case while agreeing numerically on all 38/38 engine pairs to within $9.54 times 10^(-7)$ relative error.

  Crucially, decomposing the speedup reveals *two distinct, complementary sources of gain*: (1) even single-threaded (`Rust-1T`, `--no-parallel-lp`), `prismulti` achieves a *3.78×* geometric-mean speedup over Java PRISM `MTBDD` by eliminating JNI overhead, replacing general LP calls on trivial/pure/$2 times 2$ matrix games with analytical fast paths, and fusing qualitative precomputation; (2) on compute-heavy mixed-strategy benchmarks, Lace work-stealing adds a further *2.2×--4.5×* multicore speedup (`Rust-MT`), completely eliminating the thesis-era crossover where Java `Exp w Cache` outperformed symbolic `MTBDD` on reward queries. On memory, `prismulti` cuts peak RSS by *3.59×--6.64×* on average, while exposing one notable outlier (`Aloha Backoff 3` expected time, 588.9 MB vs. 345.6 MB in PRISM `MTBDD`) caused by Sylvan's lazy power-of-two table sizing and deferred GC during floating-point value iteration.
]

= Experimental Setup & Correctness Verification

All benchmarks were executed sequentially on an otherwise idle *Apple M5* machine (10 logical cores, `Darwin 27.2.0`), comparing `prismulti` compiled with `rustc 1.95.0 (59807616e 2026-04-14)` in `--release` mode against Java PRISM-games's `MTBDD` (CUDD + JNI `lp_solve`) and `Exp w Cache` engines:

- *Modes evaluated:* `Rust-MT` (`PRISM_SYLVAN_WORKERS=0`, all 10 Lace workers, parallel LP solving), `Rust-1T` (`PRISM_SYLVAN_WORKERS=1 --no-parallel-lp`), PRISM `MTBDD`, and PRISM `Exp w Cache` (checking only).
- *Parameters & methodology:* Value-iteration convergence threshold $epsilon = 10^(-6)$ across all engines (matching PRISM's default `termCritParam`); Sylvan memory cap `1 GiB`; 3 repetitions per configuration reporting arithmetic mean (`Constr + Check` internal phase timers matching PRISM's harness) and OS-kernel peak resident set size (`ru_maxrss` via `os.wait4`). `User Centric` (2 construction cases) is omitted as it uses `ceil(...)` and exhausts memory symbolically in PRISM.
- *Correctness cross-check:* All *38/38* `(Rust-MT, Rust-1T)` × `(MTBDD, Exp w Cache)` numerical result pairs agree within a maximum relative error of *$9.54 times 10^(-7)$* (maximum absolute difference $4.34 times 10^(-6)$ on `Aloha Backoff 3 R{"time"}min=? (Small)` vs. `Exp w Cache`), well inside $epsilon = 10^(-6)$. Reachable state counts and transition counts match identically across every model, scaling up to *3,725,898 states* and *19,010,873 transitions* (`Aloha Backoff 3 Large`).

= Key Conclusions

== Unconditional Model-Checking Dominance (19/19 Wins) & Reversing the Explicit Crossover

`Rust-MT` is the fastest engine on *19 out of 19* model-checking benchmarks against both Java PRISM `MTBDD` (*6.77×* geometric mean; range *2.64×--13.96×*) and `Exp w Cache` (*23.18×* geometric mean; range *2.55×--305.32×*, or *20.65×* excluding one high-variance outlier in `Exp w Cache`). Notably, even single-threaded `Rust-1T` wins *19/19* against both PRISM engines (*3.78×* vs. `MTBDD`, *12.94×* vs. `Exp w Cache`).

A central finding of the original Java thesis was a trade-off between symbolic and explicit-with-cache verification: on *7 of the 11 expected-reward benchmarks* (`Aloha Backoff 3 R{"time"}`, `Robot Coordination R{"time1"}`, `IDS Simple R{"damage"}`, and `IDS Simple R{"i_damage"} Large`), Java PRISM `Exp w Cache` actually outperformed Java PRISM `MTBDD` because continuous floating-point reward values reduce MTBDD sharing and trigger high per-node JNI `lp_solve` overhead. `prismulti` *eliminates this crossover*:

- On those exact reward-heavy benchmarks, `Rust-MT` beats `MTBDD` by *3.44×--13.96×* (*8.09×* geomean across all 11 reward queries vs. *5.30×* across the 8 probability queries) and beats `Exp w Cache` by *2.55×--9.58×*.
- On large-transition probability benchmarks where explicit engines struggle to build or precompute transitions, symbolic advantages compound dramatically: on `Jamming 6 (Medium)` (10,241 states, 4.46M transitions), `Exp w Cache` spends `5.37s` on construction and `10.06s` on qualitative precomputation (`16.54s` total, `1,186.7 MB` RSS), whereas `Rust-MT` completes the entire run in *0.054s* (*305.3×* faster) using *27.4 MB* (*43.3×* less RAM).

== Disentangling Single-Threaded Engine Gains from Lace Multicore Scaling

Comparing `MTBDD`, `Rust-1T`, and `Rust-MT` separates architectural/algorithmic speedups from multicore parallelism (@fig-speedup):

#figure(
  kind: image,
  supplement: [Figure],
  block(
    width: 100%,
    breakable: false,
    fill: rgb("#fcfcfd"),
    stroke: 0.6pt + luma(210),
    inset: (x: 8pt, y: 7pt),
    radius: 3pt,
    [
      #align(right)[
        #text(size: 7.8pt)[
          #box(width: 9pt, height: 5pt, fill: accent-blue, radius: 1pt) `MTBDD / Rust-MT` (10 cores, total)
          #h(10pt)
          #box(width: 9pt, height: 5pt, fill: rgb("#93c5fd"), radius: 1pt) `MTBDD / Rust-1T` (1 core, total)
        ]
      ]
      #v(0.2em)
      #stack(
        dir: ttb,
        spacing: 3.4pt,
        bar-row("Jamming 4 Pmax (S)", 3.07, 2.64, 14.5),
        bar-row("Jamming 4 Pmax (M)", 2.64, 3.82, 14.5),
        bar-row("Jamming 6 Pmax (S)", 2.81, 2.76, 14.5),
        bar-row("Jamming 6 Pmax (M)", 2.55, 4.20, 14.5),
        bar-row("Jamming 6 R{rew} (S)", 3.86, 6.22, 14.5),
        bar-row("Jamming 6 R{rew} (M)", 4.50, 13.96, 14.5),
        bar-row("Aloha 3 Pmax (S)", 12.12, 10.14, 14.5),
        bar-row("Aloha 3 Pmax (M)", 9.42, 9.59, 14.5),
        bar-row("Aloha 3 R{time} (S)", 1.56, 3.44, 14.5),
        bar-row("Aloha 3 R{time} (M)", 1.30, 4.65, 14.5),
        bar-row("Robot Coord Pmax (M)", 1.91, 6.14, 14.5),
        bar-row("Robot Coord Pmax (L)", 2.11, 8.89, 14.5),
        bar-row("Robot Coord R{time1} (S)", 3.32, 10.84, 14.5),
        bar-row("Robot Coord R{time1} (M)", 3.26, 13.15, 14.5),
        bar-row("IDS R{damage} (S)", 5.54, 8.51, 14.5),
        bar-row("IDS R{damage} (M)", 4.78, 11.18, 14.5),
        bar-row("IDS R{i_damage} (S)", 7.89, 6.34, 14.5),
        bar-row("IDS R{i_damage} (M)", 7.23, 8.64, 14.5),
        bar-row("IDS R{i_damage} (L)", 6.08, 9.44, 14.5),
        line(length: 100%, stroke: 0.4pt + luma(200)),
        bar-row(text(weight: "bold")[Geometric Mean (19 cases)], 3.78, 6.77, 14.5, c1: rgb("#5eead4"), c2: accent-teal),
      )
    ],
  ),
  caption: [Model-checking speedup of `prismulti` over Java PRISM `MTBDD`, decomposed into single-threaded engine advantage (`Rust-1T`, light bar) and combined multicore advantage (`Rust-MT`, dark bar).],
) <fig-speedup>

#block(breakable: false)[
  *1. Why `Rust-1T` achieves 3.78× without parallelism:*
  - *Analytical minimax fast paths:* Every $1 times n$, $m times 1$, pure saddle-point, and $2 times 2$ zero-sum game is solved in closed-form arithmetic without constructing an LP. This explains why `IDS Simple` (strictly $2 times 2$ action matrices) is *4.78×--7.89×* faster even on 1 thread, and `Aloha Backoff 3 Pmax` reaches *9.42×--12.12×*.
  - *Zero JNI marshalling & fused qualitative operators:* Java PRISM crosses JNI on every CUDD node operation and `lp_solve` call, whereas `prismulti` invokes `microlp` natively and fuses qualitative precomputation (`bdd_implies_then_forallabs`), yielding *3.58×* faster precomputation (`Q`) and *4.14×* faster quantitative iteration (`V`) in 1T.
  - *Mixed-LP parity:* On benchmarks dominated by larger mixed-strategy matrix games (`Aloha Backoff 3 R{"time"}`, `Robot Coordination Pmax`), pure-Rust `microlp` vs. native C `lp_solve` yields a smaller 1T margin (*1.30×--2.11×*)---precisely where multicore LP solving delivers its largest payoff.
]

#block(breakable: false)[
  *2. Lace multicore scaling (`Rust-1T / Rust-MT`):*
  - Overall geometric-mean parallel speedup is *1.79×* (*2.00×* on quantitative `V`), pulled down by four tiny `<65 ms` benchmarks (`Jamming 4/6 Pmax Small`, `Aloha Pmax Small`, `IDS i_damage Small`) where Lace synchronization overhead causes 0.80×--0.98× ratios.
  - Across all compute-heavy benchmarks (`Rust-1T > 0.4s`), Lace work-stealing achieves *2.20×--4.20×* end-to-end speedup (and up to *4.50×* on quantitative `V` for `Robot Coordination Pmax Large`: `2.345s` → `0.521s`, *4.11×* on `Robot Coordination R{"time1"} Medium`, *3.64×* on `Aloha R{"time"} Medium`, and *3.21×* on `Jamming 6 R{"rew"} Medium`).
  - Scaling peaks near *4.2×--4.5×* on 10 logical cores due to two structural ceilings: (a) Apple M5's asymmetric performance/efficiency core topology, and (b) Amdahl's Law inside each value-iteration step (`add_find_action_roots` currently performs a single-threaded DAG walk before parallel LP dispatch, followed by unique-table contention during `add_substitute_subtrees`).
]

== Two Model-Construction Regimes & Asymptotic $O(R)$ vs. $O(R^2)$ Scaling

Across the 17 construction benchmarks, `prismulti` beats Java PRISM `MTBDD` by *3.48×* (`Rust-1T`, 16/17 wins) and *2.88×* (`Rust-MT`, 16/17 wins); excluding the extreme `IDS Simple` outlier, `prismulti` remains *1.98×* (`Rust-1T`) and *1.78×* (`Rust-MT`) faster across the other 14 models. Construction splits cleanly into two regimes:

- *Small-DD / high-diameter sequential-BFS regime (13/17 models):* `Rust-1T` outperforms `Rust-MT` (`1T/MT` = 0.44×--0.92×). On `IDS Simple`, reachability executes 10,001--40,001 strictly sequential BFS steps over ≈160-node BDDs, so per-call Lace dispatch overhead across 10 workers makes `Rust-MT` ≈1.8× slower than `Rust-1T` (`0.279s` vs. `0.150s` at `rounds=40000`). On `Jamming 4`, `Aloha Backoff 3`, and `Robot Coordination 2`, total construction finishes in 5--48 ms, leaving too little DD work per call to amortize worker wakeups.
- *Dense-DD arithmetic regime (4/17 models):* Once transition and reward ADDs grow beyond ≈30k--766k nodes with heavy multi-variable arithmetic (`pow`, `min`, `floor`), Sylvan's parallel DD engine overtakes `Rust-1T` cleanly: *1.34×--1.39×* on `Power Control 2 (Medium/Large)` and *1.19×--2.02×* on `Public Good (Medium/Large)` (`0.602s` → `0.299s`, beating PRISM `MTBDD`'s `1.674s` by *5.61×*).
- *Asymptotic scaling victory on `IDS Simple` ($O(R log R)$ vs. $Theta(R^2)$):* Doubling `rounds = 10k` → `20k` → `40k` scales `prismulti` *linearly* (`0.041s` → `0.078s` → `0.150s`, factors `1.88×` and `1.93×`), whereas Java PRISM `MTBDD` scales *quadratically* (`1.040s` → `3.771s` → `14.124s`, factors `3.63×` and `3.75×`), growing speedup from *25.1×* → *48.4×* → *94.2×* (`Rust-1T`) and *14.4×* → *26.8×* → *50.6×* (`Rust-MT`). Profiling PRISM's phases shows that *reachability itself scales linearly in both engines* (`0.05s` → `0.10s` in PRISM's `PM_Reachability` vs. `0.041s` → `0.078s` total in `Rust-1T`). Over 95% of PRISM's runtime occurs *before* reachability during translation of `(r' = r + 1)` in `Modules2MTBDD.translateUpdateElement`: PRISM materializes two full $(R+1)$-leaf integer ADDs (`tmp1` over `r'` and `tmp2` over `r`, disjoint variable sets with distinct leaf values per subtree) and calls `JDD.Apply(JDD.EQUALS, tmp1, tmp2)`. Because `Cudd_addEquals` only terminates at constant leaves and has no value-range pruning, `Cudd_addApply` visits the entire $(R+1) times (R+1) = Theta(R^2)$ Cartesian product of leaf pairs (despite the result reducing back to $approx 3 log_2 R$ nodes). In contrast, `prismulti` translates `(r' = r + 1)` and `r < rounds` directly into $O(log R)$-node bitwise BDDs (`encode_add_const_bdd`, `encode_le_bdd`) in `<1 ms`, leaving only linear $O(R log R)$ frontier-BFS reachability.

== Memory Footprint & the Sylvan Deferred-GC Outlier

Eliminating the ≈125 MB JVM baseline reduces peak RSS dramatically on almost every benchmark:

- *Model construction (17/17 wins):* `prismulti` uses *18--48 MB* across 16 of 17 models vs. PRISM's *127--170 MB* (*5.47×* geometric-mean reduction), and *167.4 MB vs. 287.7 MB* (*1.72×* lower) on `Public Good (Large)` (766k ADD nodes).
- *Model checking (18/19 wins):* `Rust-MT` uses *3.59×* less peak RSS than `MTBDD` (up to *8.27×*) and *6.64×* less than `Exp w Cache` (up to *43.26×* on `Jamming 6 Medium`: `27.4 MB` vs. `1,186.7 MB`).

#callout(
  "Notable Engineering Finding: Peak RSS Spike on Aloha Backoff 3 R{\"time\"} (Medium)",
  accent: accent-rose,
  fill: rgb("#fff1f2"),
)[
  On `Aloha Backoff 3 R{"time"}min=? [F s1=3] (Medium)` (30,604 states), `prismulti` is the *only* benchmark where Rust uses more memory than Java PRISM: *588.9 MB* (`Rust-MT`) / *553.1 MB* (`Rust-1T`) vs. *345.6 MB* (`MTBDD`) and *525.0 MB* (`Exp w Cache`).

  *Root cause:* Unlike CUDD's incremental reference-counted node reclamation, Sylvan allocates its lock-free unique table and operation cache in *powers of two* up to `PRISM_SYLVAN_MEMORY_CAP` (configured at `1 GiB`) and defers GC until occupancy nears the current table threshold. During continuous-leaf floating-point value iteration (where 30k states generate distinct `f64` leaves each iteration, compounded by monotonically incrementing `epoch` keys in `add_substitute_subtrees`'s `Sylvan_mtbdd_uapply` that prevent cache reuse across sweeps), Sylvan expands into the 512 MiB table/cache tier before garbage collection triggers. Tuning `PRISM_SYLVAN_TABLE_RATIO` / memory caps or periodically clearing the operation cache / triggering Sylvan GC between VI iterations is a high-leverage optimization for future work.
]

== Symbolic Compactness: Transition ADD Node Counts

Transition matrix ADD sizes reveal a model-dependent variable-ordering trade-off between `prismulti` (module-declaration state order with interleaved `(curr, next)` strictly above binary per-player `Act` bits) and PRISM/CUDD:

- `prismulti` achieves *4.9×--6.4× fewer ADD nodes* on `Jamming 4` (`4,363` vs. `28,070` on Large) and *1.9×--2.3× fewer* on `Aloha Backoff 3` (`34,033` vs. `63,500` on Large), which contributes directly to fast `Jamming`/`Aloha` checking and compact memory.
- Both engines produce near-identical node counts on `Public Good` (`766,099` vs. `759,373`, `+0.9%`) and `IDS Simple` (`173` vs. `155`, `+18` nodes).
- PRISM produces *1.17×--1.34× fewer nodes* on `Robot Coordination 2` (`2,728` vs. `3,417`) and `Power Control 2` (`39,361` vs. `52,811`), suggesting variable-reordering heuristics could yield further gains on multi-variable arithmetic models.

== Methodological Caveats & Threats to Validity

1. *High-variance outlier in `Exp w Cache`:* On `Robot Coordination Pmax (Medium)` (`l=10`, 9,802 states), PRISM `Exp w Cache` recorded a mean precomputation time of `38.20s` with sample standard deviation *`62.13s`* (making `l=10` 3.2× slower than `l=13`'s `11.04s`, `std = 0.32s`). Even when excluding this benchmark entirely, `Rust-MT` still achieves a *20.65×* geometric-mean speedup over `Exp w Cache`.
2. *Internal vs. wall-clock timers:* `Total` sums internal `Constr + Check` phase timers to match Java PRISM's benchmark harness (which excludes ≈100--300 ms of JVM startup). Raw CSV traces show full OS wall-clock overhead (`WallTimeAvg - Total`) in `prismulti` is only *4--10 ms* across nearly all models (and `75 ms` teardown on 766k-node `Public Good Large`), so including process startup would widen the Rust advantage further.
3. *Sample size & hardware specificity:* Matching the thesis protocol (`3` runs per point) yields `<3%` relative standard deviation across virtually all Rust and PRISM `MTBDD` runs, though 5--10 runs with 95% confidence intervals are advisable for formal publication. Results reflect Apple M5's unified memory and heterogeneous P/E core layout; homogeneous x86\_64 server CPUs may scale further on LP-dominated runs.

#pagebreak()

= Complete Benchmark Data

#let tbl-style = (
  inset: (x: 3.0pt, y: 2.8pt),
  stroke: (x: none, y: 0.4pt + luma(215)),
)

== Model Checking: End-to-End Time, Peak RSS & Speedups

#figure(
  {
    set text(size: 7.0pt)
    table(
      columns: (3.35cm, 1.45cm, auto, auto, auto, auto, auto, auto, auto, auto, auto, auto, auto),
      align: (left, left, right, right, right, right, right, right, right, right, right, right, right),
      ..tbl-style,
      fill: (x, y) => if y == 0 { rgb("#e2e8f0") } else if y == 20 { rgb("#eff6ff") } else if calc.odd(y) { white } else { rgb("#f8fafc") },
      table.header(
        [*Benchmark*], [*Args*], [*States*], [*MT \ (s)*], [*MT \ MB*], [*1T \ (s)*], [*1T \ MB*], [*MTBDD \ (s)*], [*MB*], [*ExpC \ (s)*], [*MB*], [*MB / \ MT*], [*Exp / \ MT*],
      ),
      [Jamming 4: `Pmax` (S)], [`slots=10`], [1,195], [0.014], [21.2], [*0.012*], [19.6], [0.038], [135.3], [0.484], [302.8], [2.64×], [33.6×],
      [Jamming 4: `Pmax` (M)], [`slots=23`], [5,121], [*0.044*], [25.7], [0.064], [22.5], [0.168], [167.3], [2.991], [471.7], [3.82×], [68.1×],
      [Jamming 6: `Pmax` (S)], [`slots=10`], [2,389], [*0.016*], [21.6], [0.016], [19.9], [0.045], [142.7], [1.795], [481.1], [2.76×], [109.4×],
      [Jamming 6: `Pmax` (M)], [`slots=23`], [10,241], [*0.054*], [27.4], [0.089], [23.9], [0.228], [171.0], [16.541], [1186.7], [4.20×], [305.3×],
      [Jamming 6: `R{rew}` (S)], [`slots=10`], [2,389], [*0.033*], [27.8], [0.053], [25.3], [0.204], [173.4], [1.774], [486.5], [6.22×], [54.1×],
      [Jamming 6: `R{rew}` (M)], [`slots=23`], [10,241], [*0.212*], [155.1], [0.659], [143.0], [2.961], [377.6], [11.635], [1203.9], [*13.96×*], [54.9×],
      [Aloha 3: `Pmax` (S)], [`bc=4,D=4`], [163,722], [0.049], [25.7], [*0.041*], [24.6], [0.494], [169.7], [2.879], [685.8], [10.14×], [59.1×],
      [Aloha 3: `Pmax` (M)], [`bc=4,D=5`], [227,243], [*0.061*], [28.0], [0.062], [26.7], [0.582], [175.3], [4.686], [804.4], [9.59×], [77.2×],
      [Aloha 3: `R{time}` (S)], [`bc=2,D=2`], [6,083], [*0.210*], [92.3], [0.463], [89.5], [0.724], [248.5], [0.536], [312.7], [3.44×], [2.55×],
      [Aloha 3: `R{time}` (M)], [`bc=3,D=3`], [30,604], [*1.009*], [#text(fill: accent-rose, weight: "bold")[588.9]], [3.599], [553.1], [4.686], [345.6], [4.091], [525.0], [4.65×], [4.06×],
      [Robot Coord: `Pmax` (M)], [`q=.1,l=10`], [9,802], [*0.209*], [151.5], [0.669], [142.7], [1.280], [301.9], [38.949#super[\*]], [428.8], [6.14×], [186.7×],
      [Robot Coord: `Pmax` (L)], [`q=.1,l=13`], [28,225], [*0.583*], [321.1], [2.450], [296.0], [5.179], [688.6], [12.939], [682.7], [8.89×], [22.2×],
      [Robot Coord: `R{time1}` (S)], [`q=.1,l=8`], [3,970], [*0.138*], [93.2], [0.450], [90.0], [1.493], [299.6], [1.017], [330.5], [10.84×], [7.38×],
      [Robot Coord: `R{time1}` (M)], [`q=.1,l=10`], [9,802], [*0.411*], [303.4], [1.659], [279.2], [5.408], [533.3], [2.793], [425.5], [*13.15×*], [6.79×],
      [IDS: `R{damage}` (S)], [`r=250`], [501], [*0.146*], [84.3], [0.224], [74.0], [1.242], [267.1], [1.013], [289.3], [8.51×], [6.94×],
      [IDS: `R{damage}` (M)], [`r=500`], [1,001], [*0.433*], [171.7], [1.013], [166.8], [4.840], [271.7], [3.167], [304.2], [11.18×], [7.31×],
      [IDS: `R{i_damage}` (S)], [`r=250`], [501], [0.065], [23.3], [*0.052*], [21.4], [0.409], [192.7], [0.618], [277.0], [6.34×], [9.58×],
      [IDS: `R{i_damage}` (M)], [`r=500`], [1,001], [*0.174*], [42.7], [0.208], [39.9], [1.506], [262.0], [1.570], [285.1], [8.64×], [9.01×],
      [IDS: `R{i_damage}` (L)], [`r=750`], [1,501], [*0.348*], [78.0], [0.541], [74.0], [3.286], [263.7], [3.107], [283.8], [9.44×], [8.93×],
      table.hline(stroke: 0.8pt + slate-dark),
      [*Geometric Mean (19)*], [---], [---], [*1.00×*], [---], [1.79×], [---], [6.77×], [3.59×], [23.18×], [6.64×], [*6.77×*], [*23.18×*],
    )
  },
  caption: [Model checking total time (`Constr + Check`, seconds), peak RSS (MB), and speedup ratios (`MTBDD / Rust-MT` and `Exp w Cache / Rust-MT`). Bold times denote the fastest engine per row; #super[\*] denotes the high-variance `Exp w Cache` outlier (`std = 62.13s`). In all Aloha cases `q=0.8`; in IDS cases `K=rounds`.],
) <tbl-check>

== Model Checking: Phase Breakdown (`Constr / Qual / Quant`)

#figure(
  {
    set text(size: 7.0pt)
    table(
      columns: (3.45cm, 1.45cm, 1fr, 1fr, 1fr, 1fr, auto),
      align: (left, left, right, right, right, right, right),
      ..tbl-style,
      fill: (x, y) => if y == 0 { rgb("#e2e8f0") } else if y == 20 { rgb("#eff6ff") } else if calc.odd(y) { white } else { rgb("#f8fafc") },
      table.header(
        [*Benchmark*], [*Args*], [*Rust-MT (C/Q/V)*], [*Rust-1T (C/Q/V)*], [*MTBDD (C/Q/V)*], [*ExpC (C/Q/V)*], [*1T/MT \ (V)*],
      ),
      [Jamming 4: `Pmax` (S)], [`slots=10`], [0.005/0.001/0.008], [0.004/0.001/0.008], [0.009/0.002/0.027], [0.228/0.205/0.050], [1.02×],
      [Jamming 4: `Pmax` (M)], [`slots=23`], [0.007/0.005/0.032], [0.004/0.003/0.057], [0.009/0.008/0.151], [0.779/1.904/0.308], [1.78×],
      [Jamming 6: `Pmax` (S)], [`slots=10`], [0.006/0.001/0.009], [0.005/0.001/0.011], [0.008/0.002/0.035], [1.034/0.600/0.161], [1.22×],
      [Jamming 6: `Pmax` (M)], [`slots=23`], [0.010/0.005/0.040], [0.006/0.003/0.081], [0.010/0.008/0.210], [5.368/10.062/1.111], [2.05×],
      [Jamming 6: `R{rew}` (S)], [`slots=10`], [0.006/0.000/0.026], [0.005/0.000/0.048], [0.009/0.001/0.193], [1.031/0.219/0.524], [1.83×],
      [Jamming 6: `R{rew}` (M)], [`slots=23`], [0.008/0.001/0.203], [0.006/0.000/0.652], [0.010/0.002/2.949], [5.345/1.983/4.307], [*3.21×*],
      [Aloha 3: `Pmax` (S)], [`bc=4,D=4`], [0.034/0.004/0.011], [0.023/0.005/0.013], [0.067/0.023/0.404], [0.862/1.867/0.150], [1.20×],
      [Aloha 3: `Pmax` (M)], [`bc=4,D=5`], [0.033/0.005/0.023], [0.024/0.005/0.034], [0.071/0.027/0.484], [1.190/3.147/0.349], [1.44×],
      [Aloha 3: `R{time}` (S)], [`bc=2,D=2`], [0.017/0.001/0.192], [0.011/0.002/0.450], [0.035/0.008/0.681], [0.085/0.068/0.382], [2.34×],
      [Aloha 3: `R{time}` (M)], [`bc=3,D=3`], [0.021/0.003/0.985], [0.016/0.003/3.580], [0.050/0.018/4.618], [0.228/0.281/3.582], [*3.64×*],
      [Robot Coord: `Pmax` (M)], [`q=.1,l=10`], [0.008/0.024/0.177], [0.006/0.037/0.626], [0.008/0.086/1.186], [0.396/38.197/0.356], [*3.55×*],
      [Robot Coord: `Pmax` (L)], [`q=.1,l=13`], [0.008/0.054/0.521], [0.006/0.099/2.345], [0.010/0.234/4.935], [0.911/11.042/0.986], [*4.50×*],
      [Robot Coord: `R{time1}` (S)], [`q=.1,l=8`], [0.005/0.000/0.132], [0.004/0.000/0.446], [0.009/0.001/1.483], [0.169/0.117/0.731], [*3.38×*],
      [Robot Coord: `R{time1}` (M)], [`q=.1,l=10`], [0.008/0.001/0.403], [0.006/0.000/1.653], [0.008/0.002/5.398], [0.404/0.379/2.010], [*4.11×*],
      [IDS: `R{damage}` (S)], [`r=250`], [0.005/0.002/0.139], [0.003/0.001/0.220], [0.010/0.004/1.229], [0.031/0.218/0.763], [1.58×],
      [IDS: `R{damage}` (M)], [`r=500`], [0.007/0.005/0.421], [0.004/0.002/1.007], [0.018/0.007/4.816], [0.038/0.525/2.604], [2.39×],
      [IDS: `R{i_damage}` (S)], [`r=250`], [0.005/0.002/0.057], [0.003/0.001/0.048], [0.011/0.004/0.395], [0.031/0.224/0.363], [0.83×],
      [IDS: `R{i_damage}` (M)], [`r=500`], [0.006/0.005/0.163], [0.004/0.002/0.202], [0.017/0.006/1.482], [0.038/0.526/1.007], [1.24×],
      [IDS: `R{i_damage}` (L)], [`r=750`], [0.012/0.007/0.329], [0.006/0.004/0.531], [0.023/0.010/3.253], [0.049/1.050/2.008], [1.62×],
      table.hline(stroke: 0.8pt + slate-dark),
      [*Geomean vs. Rust-MT*], [---], [1.00 / 1.00 / 1.00], [--- / 0.74× / 2.00×], [--- / 2.64× / *8.30×*], [---], [*2.00×*],
    )
  },
  caption: [Phase breakdown in seconds (`C` = model construction, `Q` = qualitative precomputation, `V` = quantitative value iteration) and Lace parallel speedup on quantitative solving (`1T / MT` on `V`).],
) <tbl-phases>

#pagebreak()

== Model Construction: Time, ADD Nodes & Peak RSS

#figure(
  {
    set text(size: 7.0pt)
    table(
      columns: (2.8cm, 2.05cm, auto, auto, auto, auto, auto, auto, auto, auto, auto, auto, auto),
      align: (left, left, right, right, right, right, right, right, right, right, right, right, right),
      ..tbl-style,
      fill: (x, y) => if y == 0 { rgb("#e2e8f0") } else if y >= 18 { rgb("#eff6ff") } else if calc.odd(y) { white } else { rgb("#f8fafc") },
      table.header(
        [*Benchmark*], [*Args*], [*States*], [*MT \ (s)*], [*1T \ (s)*], [*PRISM \ (s)*], [*Rust \ Nodes*], [*PRISM \ Nodes*], [*MT \ MB*], [*PRISM \ MB*], [*P / \ MT*], [*P / \ 1T*], [*1T / \ MT*],
      ),
      [Jamming 4 (S)], [`slots=25`], [5,965], [0.011], [*0.005*], [0.010], [1,761], [8,559], [19.0], [127.4], [0.98×], [2.25×], [0.44×],
      [Jamming 4 (M)], [`slots=50`], [21,915], [0.008], [*0.007*], [0.012], [3,040], [17,031], [19.2], [127.8], [1.44×], [1.77×], [0.81×],
      [Jamming 4 (L)], [`slots=75`], [47,865], [0.013], [*0.012*], [0.015], [4,363], [28,070], [19.8], [128.7], [1.22×], [1.33×], [0.92×],
      [Aloha 3 (S)], [`bc=3,D=5,q=.8`], [51,200], [0.023], [*0.016*], [0.054], [12,404], [27,970], [21.7], [144.6], [2.33×], [3.29×], [0.71×],
      [Aloha 3 (M)], [`bc=4,D=5,q=.8`], [227,243], [0.032], [*0.023*], [0.070], [19,207], [41,968], [23.0], [147.4], [2.18×], [2.99×], [0.73×],
      [Aloha 3 (L)], [`bc=6,D=5,q=.8`], [3,725,898], [0.066], [*0.048*], [0.138], [34,033], [63,500], [25.7], [166.6], [2.10×], [2.90×], [0.72×],
      [Power Ctrl 2 (S)], [`p=50,e=50,f=.1`], [69,386], [0.031], [*0.029*], [0.052], [16,484], [12,642], [23.6], [132.6], [1.67×], [1.80×], [0.92×],
      [Power Ctrl 2 (M)], [`p=75,e=75,f=.1`], [245,979], [*0.088*], [0.118], [0.111], [33,828], [25,417], [46.1], [135.6], [1.26×], [0.94×], [*1.34×*],
      [Power Ctrl 2 (L)], [`p=100,e=100`], [604,880], [*0.110*], [0.153], [0.243], [52,811], [39,361], [48.2], [143.1], [2.21×], [1.58×], [*1.39×*],
      [IDS Simple (S)], [`r=10000`], [20,001], [0.072], [*0.041*], [1.040], [155], [137], [19.8], [136.0], [14.36×], [25.08×], [0.57×],
      [IDS Simple (M)], [`r=20000`], [40,001], [0.141], [*0.078*], [3.771], [164], [146], [20.8], [145.6], [26.80×], [48.41×], [0.55×],
      [IDS Simple (L)], [`r=40000`], [80,001], [0.279], [*0.150*], [14.124], [173], [155], [22.7], [166.0], [*50.57×*], [*94.17×*], [0.54×],
      [Robot Coord (S)], [`q=.1,l=10`], [9,802], [0.008], [*0.006*], [0.009], [2,522], [2,149], [19.1], [127.0], [1.22×], [1.58×], [0.77×],
      [Robot Coord (M)], [`q=.1,l=20`], [159,202], [0.012], [*0.009*], [0.012], [3,417], [2,728], [19.7], [127.3], [1.03×], [1.30×], [0.79×],
      [Public Good (S)], [`k=5,e=5,f=1`], [1,005], [0.011], [*0.008*], [0.017], [13,230], [13,297], [19.7], [128.5], [1.55×], [2.09×], [0.74×],
      [Public Good (M)], [`k=10,e=10,f=1`], [11,457], [*0.031*], [0.036], [0.107], [109,375], [106,657], [27.1], [142.6], [3.51×], [2.96×], [*1.19×*],
      [Public Good (L)], [`k=20,e=20,f=1`], [112,538], [*0.299*], [0.602], [1.674], [766,099], [759,373], [167.4], [287.7], [*5.61×*], [2.78×], [*2.02×*],
      table.hline(stroke: 0.8pt + slate-dark),
      [*Geomean (all 17)*], [---], [---], [---], [---], [---], [---], [---], [---], [*5.47×*], [*2.88×*], [*3.48×*], [0.83×],
      [*Geomean (no IDS)*], [---], [---], [---], [---], [---], [---], [---], [---], [---], [*1.78×*], [*1.98×*], [---],
    )
  },
  caption: [Model construction time (seconds), transition ADD node counts, peak RSS (MB), and speedup ratios (`P / MT` = PRISM `MTBDD` / `Rust-MT`, `P / 1T` = PRISM `MTBDD` / `Rust-1T`). `Rust-1T` RSS closely tracks `Rust-MT` (≈1 MB lower across all rows).],
) <tbl-constr>

= Actionable Engineering Takeaways

The empirical profile directly motivates four concrete improvements for `prismulti`:

1. *Sylvan memory & cache management during float-heavy VI:* Cap RSS on continuous-reward VI loops (such as `Aloha Backoff 3 R{"time"}`, 588.9 MB) by evaluating periodic `sylvan_clear_cache()` / `sylvan_gc()` triggers or narrower `PRISM_SYLVAN_TABLE_RATIO` defaults when leaf cardinality grows rapidly across iterations.
2. *Eliminate the serial bottleneck in `val_min_max_hybrid`:* Parallelizing `add_find_action_roots` (or fusing action-root extraction with Lace recursion) will raise the parallel scaling ceiling on mixed-strategy benchmarks above the current *4.2×--4.5×* plateau.
3. *Adaptive worker dispatch for small/narrow DDs:* Using a single-threaded fast path when DD node counts fall below a threshold (e.g., `< 5,000` nodes during frontier BFS) would recover the *1.4×--2.3×* overhead currently paid by `Rust-MT` on small construction models and `IDS Simple` reachability (`0.279s` → `0.150s`), giving `Rust-MT` the best of both worlds automatically.
4. *State-variable ordering heuristics:* Exploring PRISM-style variable grouping or interleaving for multi-variable arithmetic games (`Power Control 2`, `Robot Coordination 2`) could close the remaining 17--34% ADD node gap on those models while preserving `prismulti`'s 2×--6× node advantage on `Jamming` and `Aloha`.
