//! Two-player zero-sum matrix-game minimax solver for hybrid symbolic CSG checking.
//!
//! Provides a pluggable [`MinimaxSolver`] trait and a default pure-Rust
//! [`MicroLpMinimaxSolver`] implementation that combines exact analytical fast paths
//! (`1 x n`, `m x 1`, general `m x n` pure saddle points, and shifted `2 x 2`
//! closed-form solutions) with `[0, 1]`-normalized primal/dual LP solving via
//! `microlp`.

use anyhow::{Result, anyhow, bail};
use microlp::{ComparisonOp, OptimizationDirection, Problem, SolveOutcome, Variable};

/// Tolerance for declaring a pure-strategy saddle point (`minimax == maximin`).
const SADDLE_EPS: f64 = 1e-12;

/// Dense 2-player zero-sum matrix game (row player maximizes, column player minimizes).
#[derive(Clone, Debug)]
pub struct MatrixGame {
    /// Number of actions available to the maximizing coalition (rows).
    pub nrows: usize,
    /// Number of actions available to the minimizing coalition (columns).
    pub ncols: usize,
    /// Row-major payoff matrix: `payoffs[i * ncols + j] = M_{i, j}`.
    pub payoffs: Vec<f64>,
}

impl MatrixGame {
    /// Creates a new dense matrix game, asserting `payoffs.len() == nrows * ncols`.
    pub fn new(nrows: usize, ncols: usize, payoffs: Vec<f64>) -> Self {
        assert_eq!(
            payoffs.len(),
            nrows * ncols,
            "MatrixGame payoffs length {} does not match {}x{}",
            payoffs.len(),
            nrows,
            ncols
        );
        Self {
            nrows,
            ncols,
            payoffs,
        }
    }

    /// Returns payoff `M_{row, col}`.
    #[inline]
    pub fn get(&self, row: usize, col: usize) -> f64 {
        self.payoffs[row * self.ncols + col]
    }
}

/// Pluggable minimax solver for two-player zero-sum matrix games.
pub trait MinimaxSolver: Send + Sync {
    /// Computes the minimax value `max_{p in Delta(m)} min_{q in Delta(n)} p^T M q`.
    fn solve(&self, game: &MatrixGame) -> Result<f64>;
}

/// Pure-Rust minimax solver combining O(mn) analytical fast paths with `microlp`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MicroLpMinimaxSolver;

impl MicroLpMinimaxSolver {
    /// Solves the `[0, 1]`-normalized game in primal form (`nrows + 1` variables):
    /// `maximize v` subject to `sum_i M'_{i,j} p_i - v >= 0` for all `j`, `sum_i p_i = 1`.
    fn solve_primal_normalized(game: &MatrixGame, min_entry: f64, inv_span: f64) -> Result<f64> {
        let mut problem = Problem::new(OptimizationDirection::Maximize);
        let v = problem.add_var(1.0, (0.0, 1.0));
        let mut p: Vec<Variable> = Vec::with_capacity(game.nrows);
        for _ in 0..game.nrows {
            p.push(problem.add_var(0.0, (0.0, 1.0)));
        }

        let mut coeffs: Vec<(Variable, f64)> = Vec::with_capacity(game.nrows + 1);
        for j in 0..game.ncols {
            coeffs.clear();
            for (i, &pi) in p.iter().enumerate() {
                let norm = (game.get(i, j) - min_entry) * inv_span;
                if norm != 0.0 {
                    coeffs.push((pi, norm));
                }
            }
            coeffs.push((v, -1.0));
            problem.add_constraint(&coeffs, ComparisonOp::Ge, 0.0);
        }

        coeffs.clear();
        for &pi in &p {
            coeffs.push((pi, 1.0));
        }
        problem.add_constraint(&coeffs, ComparisonOp::Eq, 1.0);

        let outcome = problem
            .solve()
            .map_err(|err| anyhow!("microlp primal minimax solve failed: {err:?}"))?;
        match outcome {
            SolveOutcome::Solution(sol) => Ok(sol.objective()),
            SolveOutcome::Interrupted(_) => {
                bail!("microlp primal minimax solve was unexpectedly interrupted")
            }
        }
    }

    /// Solves the `[0, 1]`-normalized game in dual form (`ncols + 1` variables):
    /// `minimize w` subject to `sum_j M'_{i,j} q_j - w <= 0` for all `i`, `sum_j q_j = 1`.
    fn solve_dual_normalized(game: &MatrixGame, min_entry: f64, inv_span: f64) -> Result<f64> {
        let mut problem = Problem::new(OptimizationDirection::Minimize);
        let w = problem.add_var(1.0, (0.0, 1.0));
        let mut q: Vec<Variable> = Vec::with_capacity(game.ncols);
        for _ in 0..game.ncols {
            q.push(problem.add_var(0.0, (0.0, 1.0)));
        }

        let mut coeffs: Vec<(Variable, f64)> = Vec::with_capacity(game.ncols + 1);
        for i in 0..game.nrows {
            coeffs.clear();
            for (j, &qj) in q.iter().enumerate() {
                let norm = (game.get(i, j) - min_entry) * inv_span;
                if norm != 0.0 {
                    coeffs.push((qj, norm));
                }
            }
            coeffs.push((w, -1.0));
            problem.add_constraint(&coeffs, ComparisonOp::Le, 0.0);
        }

        coeffs.clear();
        for &qj in &q {
            coeffs.push((qj, 1.0));
        }
        problem.add_constraint(&coeffs, ComparisonOp::Eq, 1.0);

        let outcome = problem
            .solve()
            .map_err(|err| anyhow!("microlp dual minimax solve failed: {err:?}"))?;
        match outcome {
            SolveOutcome::Solution(sol) => Ok(sol.objective()),
            SolveOutcome::Interrupted(_) => {
                bail!("microlp dual minimax solve was unexpectedly interrupted")
            }
        }
    }
}

/// Result of exact `+inf` elimination on a matrix game with entries in `R ∪ {+inf}`.
enum InfReduction {
    /// All entries are finite; solve the original game directly with zero extra allocation.
    AlreadyFinite,
    /// Every column contains at least one `+inf` entry -> exact game value is `+inf`.
    ValuePosInf,
    /// Reduced purely finite submatrix keeping only columns without `+inf`.
    ReducedFinite(MatrixGame),
}

/// Eliminates `+inf` columns from a zero-sum matrix game (and rejects `NaN` / `-inf`).
///
/// For any `M` with entries in `R ∪ {+inf}`:
/// - If every column has at least one `+inf`, the maximizer's uniform strategy guarantees `+inf`.
/// - Otherwise, any column containing `+inf` is strictly dominated for the minimizer
///   (assigning `q_j > 0` lets the maximizer play the `+inf` row for payoff `+inf`), so
///   exact game value equals the value of the submatrix retaining only finite columns.
fn strip_positive_infinity(game: &MatrixGame) -> Result<InfReduction> {
    let nrows = game.nrows;
    let ncols = game.ncols;
    let mut col_has_inf = vec![false; ncols];
    let mut any_inf = false;

    for i in 0..nrows {
        let row = &game.payoffs[i * ncols..(i + 1) * ncols];
        for (j, &val) in row.iter().enumerate() {
            if val.is_nan() || val == f64::NEG_INFINITY {
                bail!("Invalid non-finite matrix game payoff at ({i}, {j}): {val}");
            }
            if val == f64::INFINITY {
                col_has_inf[j] = true;
                any_inf = true;
            }
        }
    }

    if !any_inf {
        return Ok(InfReduction::AlreadyFinite);
    }

    let finite_cols: Vec<usize> = (0..ncols).filter(|&j| !col_has_inf[j]).collect();
    if finite_cols.is_empty() {
        return Ok(InfReduction::ValuePosInf);
    }

    let new_ncols = finite_cols.len();
    let mut reduced = Vec::with_capacity(nrows * new_ncols);
    for i in 0..nrows {
        let row = &game.payoffs[i * ncols..(i + 1) * ncols];
        for &j in &finite_cols {
            reduced.push(row[j]);
        }
    }
    Ok(InfReduction::ReducedFinite(MatrixGame::new(
        nrows, new_ncols, reduced,
    )))
}

impl MinimaxSolver for MicroLpMinimaxSolver {
    fn solve(&self, game: &MatrixGame) -> Result<f64> {
        let nrows = game.nrows;
        let ncols = game.ncols;
        if game.payoffs.len() != nrows * ncols {
            bail!(
                "MatrixGame payoffs length {} does not match {}x{}",
                game.payoffs.len(),
                nrows,
                ncols
            );
        }

        // 1. Trivial dimensions (supporting finite values and +inf).
        if nrows == 0 || ncols == 0 {
            return Ok(0.0);
        }
        if nrows == 1 {
            let mut best = f64::INFINITY;
            for &val in &game.payoffs {
                if val.is_nan() || val == f64::NEG_INFINITY {
                    bail!("Invalid matrix game payoff: {val}");
                }
                if val < best {
                    best = val;
                }
            }
            return Ok(best);
        }
        if ncols == 1 {
            let mut best = f64::NEG_INFINITY;
            for &val in &game.payoffs {
                if val.is_nan() || val == f64::NEG_INFINITY {
                    bail!("Invalid matrix game payoff: {val}");
                }
                if val > best {
                    best = val;
                }
            }
            return Ok(best);
        }

        // 1b. Exact +infinity column elimination for games with entries in R ∪ {+inf}.
        match strip_positive_infinity(game)? {
            InfReduction::AlreadyFinite => {}
            InfReduction::ValuePosInf => return Ok(f64::INFINITY),
            InfReduction::ReducedFinite(sub) => return self.solve(&sub),
        }

        // 2. Single-pass bounds and pure-strategy saddle point check (O(mn)).
        let mut min_entry = f64::INFINITY;
        let mut max_entry = f64::NEG_INFINITY;
        let mut maximin = f64::NEG_INFINITY;
        let mut col_maxs = vec![f64::NEG_INFINITY; ncols];

        for i in 0..nrows {
            let row = &game.payoffs[i * ncols..(i + 1) * ncols];
            let mut row_min = f64::INFINITY;
            for (j, &val) in row.iter().enumerate() {
                if !val.is_finite() {
                    bail!("Non-finite matrix game payoff at ({i}, {j}): {val}");
                }
                if val < min_entry {
                    min_entry = val;
                }
                if val > max_entry {
                    max_entry = val;
                }
                if val < row_min {
                    row_min = val;
                }
                if val > col_maxs[j] {
                    col_maxs[j] = val;
                }
            }
            if row_min > maximin {
                maximin = row_min;
            }
        }
        let minimax = col_maxs.into_iter().fold(f64::INFINITY, f64::min);

        let span = max_entry - min_entry;
        let saddle_tol = SADDLE_EPS * span.max(1.0);
        if minimax - maximin <= saddle_tol {
            return Ok(0.5 * (maximin + minimax));
        }

        // 3. Exact shifted closed form for 2x2 mixed-strategy games.
        //    Since step 2 eliminated all pure saddle points, `a - b - c + d != 0`.
        if nrows == 2 && ncols == 2 {
            let a = game.payoffs[0] - min_entry;
            let b = game.payoffs[1] - min_entry;
            let c = game.payoffs[2] - min_entry;
            let d = game.payoffs[3] - min_entry;
            let denom = a - b - c + d;
            if denom.abs() > 1e-15 * span.max(1.0) {
                let val = min_entry + (a * d - b * c) / denom;
                let tol = 1e-10 * span.max(1.0);
                debug_assert!(
                    val >= maximin - tol && val <= minimax + tol,
                    "2x2 closed form {val} outside [{maximin}, {minimax}]"
                );
                return Ok(val.clamp(maximin, minimax));
            }
        }

        // 4. Affine [0, 1] normalization + smaller-dimension LP (with opposite-side fallback).
        let inv_span = 1.0 / span;
        let v_norm = if nrows <= ncols {
            Self::solve_primal_normalized(game, min_entry, inv_span)
                .or_else(|_| Self::solve_dual_normalized(game, min_entry, inv_span))?
        } else {
            Self::solve_dual_normalized(game, min_entry, inv_span)
                .or_else(|_| Self::solve_primal_normalized(game, min_entry, inv_span))?
        };

        let val = min_entry + span * v_norm;
        let tol = 1e-9 * span.max(1.0);
        if val < maximin - tol || val > minimax + tol {
            bail!(
                "Minimax LP returned out-of-bounds value {val} outside [{maximin}, {minimax}] for {nrows}x{ncols} game"
            );
        }
        Ok(val.clamp(maximin, minimax))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected}, got {actual} (diff = {})",
            (actual - expected).abs()
        );
    }

    #[test]
    fn trivial_dimensions_and_pure_saddle_points() {
        let solver = MicroLpMinimaxSolver;

        // Empty game.
        assert_close(
            solver.solve(&MatrixGame::new(0, 0, vec![])).unwrap(),
            0.0,
            1e-12,
        );

        // 1 x n (minimizer picks min).
        assert_close(
            solver
                .solve(&MatrixGame::new(1, 3, vec![0.7, 0.2, 0.9]))
                .unwrap(),
            0.2,
            1e-12,
        );

        // m x 1 (maximizer picks max).
        assert_close(
            solver
                .solve(&MatrixGame::new(3, 1, vec![0.1, 0.85, 0.4]))
                .unwrap(),
            0.85,
            1e-12,
        );

        // All-equal matrix.
        assert_close(
            solver.solve(&MatrixGame::new(3, 3, vec![0.42; 9])).unwrap(),
            0.42,
            1e-12,
        );

        // 3 x 3 with pure saddle point at (1, 1) = 0.5:
        //   [0.1, 0.4, 0.9]  -> row min 0.1
        //   [0.6, 0.5, 0.8]  -> row min 0.5  (maximin = 0.5)
        //   [0.2, 0.3, 0.7]  -> row min 0.2
        //   col max: 0.6, 0.5, 0.9 -> minimax = 0.5
        let saddle = MatrixGame::new(3, 3, vec![0.1, 0.4, 0.9, 0.6, 0.5, 0.8, 0.2, 0.3, 0.7]);
        assert_close(solver.solve(&saddle).unwrap(), 0.5, 1e-12);
    }

    #[test]
    fn two_by_two_mixed_strategy_games_and_lp_agreement() {
        let solver = MicroLpMinimaxSolver;

        // Matching pennies (0/1): value = 0.5.
        let mp = MatrixGame::new(2, 2, vec![1.0, 0.0, 0.0, 1.0]);
        assert_close(solver.solve(&mp).unwrap(), 0.5, 1e-12);

        // Asymmetric 2x2: [[3, 0], [1, 4]] -> (12 - 0) / (3 - 0 - 1 + 4) = 12/6 = 2.0.
        let asym = MatrixGame::new(2, 2, vec![3.0, 0.0, 1.0, 4.0]);
        let analytical = solver.solve(&asym).unwrap();
        assert_close(analytical, 2.0, 1e-12);

        // Cross-check analytical 2x2 against both primal and dual LPs directly.
        let primal =
            0.0 + 4.0 * MicroLpMinimaxSolver::solve_primal_normalized(&asym, 0.0, 0.25).unwrap();
        let dual =
            0.0 + 4.0 * MicroLpMinimaxSolver::solve_dual_normalized(&asym, 0.0, 0.25).unwrap();
        assert_close(primal, 2.0, 1e-10);
        assert_close(dual, 2.0, 1e-10);
    }

    #[test]
    fn three_by_three_rock_paper_scissors() {
        let solver = MicroLpMinimaxSolver;

        // Standard RPS (-1, 0, +1): value = 0.0.
        let rps = MatrixGame::new(
            3,
            3,
            vec![
                0.0, -1.0, 1.0, // Rock
                1.0, 0.0, -1.0, // Paper
                -1.0, 1.0, 0.0, // Scissors
            ],
        );
        assert_close(solver.solve(&rps).unwrap(), 0.0, 1e-10);

        // Probability-shifted RPS (0, 0.5, 1): value = 0.5.
        let rps_prob = MatrixGame::new(
            3,
            3,
            vec![
                0.5, 0.0, 1.0, //
                1.0, 0.5, 0.0, //
                0.0, 1.0, 0.5, //
            ],
        );
        assert_close(solver.solve(&rps_prob).unwrap(), 0.5, 1e-10);
    }

    #[test]
    fn asymmetric_rectangular_games_and_primal_dual_consistency() {
        let solver = MicroLpMinimaxSolver;

        // 3 x 4 game (exercises primal path since nrows < ncols).
        let game_3x4 = MatrixGame::new(
            3,
            4,
            vec![
                0.2, 0.8, 0.1, 0.6, //
                0.7, 0.1, 0.9, 0.3, //
                0.4, 0.5, 0.4, 0.8, //
            ],
        );
        let v_3x4 = solver.solve(&game_3x4).unwrap();
        let min_e = 0.1;
        let span = 0.8;
        let p_val = min_e
            + span
                * MicroLpMinimaxSolver::solve_primal_normalized(&game_3x4, min_e, 1.0 / span)
                    .unwrap();
        let d_val = min_e
            + span
                * MicroLpMinimaxSolver::solve_dual_normalized(&game_3x4, min_e, 1.0 / span)
                    .unwrap();
        assert_close(v_3x4, p_val, 1e-10);
        assert_close(p_val, d_val, 1e-10);

        // Transpose & negate -> 4 x 3 game (exercises dual path since ncols < nrows).
        // By minimax duality, val(-M^T) = -val(M).
        let mut neg_t = vec![0.0; 12];
        for i in 0..3 {
            for j in 0..4 {
                neg_t[j * 3 + i] = -game_3x4.get(i, j);
            }
        }
        let game_4x3 = MatrixGame::new(4, 3, neg_t);
        let v_4x3 = solver.solve(&game_4x3).unwrap();
        assert_close(v_4x3, -v_3x4, 1e-10);
    }

    #[test]
    fn extreme_payoff_scaling_and_jamming_3x3_game() {
        let solver = MicroLpMinimaxSolver;

        // Jamming-style 3x3 asymmetric game:
        // User sends on ch 1, 2, 3; jammer jams ch 2, 3, 4.
        // Suppose ch 1 free prob = 0.25, ch 2 = 0.75, ch 3 = 0.75:
        //   send1 vs jam2,3,4 -> [0.25, 0.25, 0.25]
        //   send2 vs jam2,3,4 -> [0.00, 0.75, 0.75]
        //   send3 vs jam2,3,4 -> [0.75, 0.00, 0.75]
        // Jammer mixes 50/50 jam2/jam3 -> send2/send3 get 0.375 > 0.25 -> value = 0.375.
        let jam = MatrixGame::new(
            3,
            3,
            vec![
                0.25, 0.25, 0.25, //
                0.0, 0.75, 0.75, //
                0.75, 0.0, 0.75, //
            ],
        );
        assert_close(solver.solve(&jam).unwrap(), 0.375, 1e-10);

        // Tiny scale (1e-7).
        let tiny = MatrixGame::new(
            3,
            3,
            vec![
                0.0, -1e-7, 1e-7, //
                1e-7, 0.0, -1e-7, //
                -1e-7, 1e-7, 0.0, //
            ],
        );
        assert_close(solver.solve(&tiny).unwrap(), 0.0, 1e-15);

        // Large shifted scale (1e7 + asymmetric 3x3).
        let large = MatrixGame::new(
            3,
            3,
            vec![
                1e7 + 0.25,
                1e7 + 0.25,
                1e7 + 0.25,
                1e7 + 0.0,
                1e7 + 0.75,
                1e7 + 0.75,
                1e7 + 0.75,
                1e7 + 0.0,
                1e7 + 0.75,
            ],
        );
        assert_close(solver.solve(&large).unwrap(), 1e7 + 0.375, 1e-7);

        // Shifted 2x2 with large offset (tests cancellation-safe shifted formula).
        let shifted_2x2 = MatrixGame::new(2, 2, vec![1e7 + 3.0, 1e7, 1e7 + 1.0, 1e7 + 4.0]);
        assert_close(solver.solve(&shifted_2x2).unwrap(), 1e7 + 2.0, 1e-9);
    }

    #[test]
    fn positive_infinity_elimination_and_negative_payoffs() {
        let solver = MicroLpMinimaxSolver;

        // 1 x n with +inf: minimizer avoids +inf if any finite entry exists.
        assert_close(
            solver
                .solve(&MatrixGame::new(
                    1,
                    3,
                    vec![f64::INFINITY, 4.5, f64::INFINITY],
                ))
                .unwrap(),
            4.5,
            1e-12,
        );
        assert_eq!(
            solver
                .solve(&MatrixGame::new(1, 2, vec![f64::INFINITY, f64::INFINITY]))
                .unwrap(),
            f64::INFINITY
        );

        // m x 1 with +inf: maximizer picks +inf immediately.
        assert_eq!(
            solver
                .solve(&MatrixGame::new(2, 1, vec![3.0, f64::INFINITY]))
                .unwrap(),
            f64::INFINITY
        );

        // All-+inf row -> +inf.
        assert_eq!(
            solver
                .solve(&MatrixGame::new(
                    2,
                    2,
                    vec![f64::INFINITY, f64::INFINITY, 1.0, 2.0]
                ))
                .unwrap(),
            f64::INFINITY
        );

        // Mixed +inf game with NO all-+inf row (uniform row strategy guarantees +inf).
        assert_eq!(
            solver
                .solve(&MatrixGame::new(
                    2,
                    2,
                    vec![f64::INFINITY, 1.0, 1.0, f64::INFINITY]
                ))
                .unwrap(),
            f64::INFINITY
        );

        // Dominated +inf column pruned, leaving 2x1 finite column [10, 1] -> max = 10.
        assert_close(
            solver
                .solve(&MatrixGame::new(2, 2, vec![f64::INFINITY, 10.0, 0.0, 1.0]))
                .unwrap(),
            10.0,
            1e-12,
        );

        // Dominated +inf column pruned, leaving 2x2 matching game [[2, 0], [0, 2]] -> value = 1.0.
        assert_close(
            solver
                .solve(&MatrixGame::new(
                    2,
                    3,
                    vec![f64::INFINITY, 2.0, 0.0, 0.0, 0.0, 2.0],
                ))
                .unwrap(),
            1.0,
            1e-12,
        );

        // Signed negative reward 2x2 game: [[-3, 1], [2, -4]] -> (12 - 2)/(-3 - 1 - 2 - 4) = 10/-10 = -1.0.
        assert_close(
            solver
                .solve(&MatrixGame::new(2, 2, vec![-3.0, 1.0, 2.0, -4.0]))
                .unwrap(),
            -1.0,
            1e-12,
        );

        // Reject NaN and -inf cleanly.
        assert!(
            solver
                .solve(&MatrixGame::new(2, 2, vec![f64::NAN, 0.0, 0.0, 1.0]))
                .is_err()
        );
        assert!(
            solver
                .solve(&MatrixGame::new(
                    2,
                    2,
                    vec![f64::NEG_INFINITY, 0.0, 0.0, 1.0]
                ))
                .is_err()
        );
    }
}
