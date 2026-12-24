//! Abstract syntax tree (AST) types for PRISM DTMC/MDP models and properties.

pub mod utils;

use std::ops::{Deref, DerefMut};

/// Top-level model AST parameterized by [`ModelKind`] (`Dtmc` or `Mdp`).
#[derive(Clone, Debug)]
pub struct Ast<M: ModelKind> {
    /// Model-kind-independent declarations (modules, constants, renames, labels).
    pub basic: BasicAst,
    /// Marker/extension data specific to the model kind.
    pub model: M,
    /// Properties attached to the model (e.g., from `--prop-file`).
    pub properties: Vec<M::Property>,
}

/// Marker trait associating a PRISM model family with its property AST type.
pub trait ModelKind {
    /// Property query type for this model kind.
    type Property: Clone + std::fmt::Debug + std::fmt::Display;
}

/// Marker type for Discrete-Time Markov Chains (DTMCs).
#[derive(Clone, Debug, Default)]
pub struct Dtmc;

impl ModelKind for Dtmc {
    type Property = DTMCProperty;
}

/// Marker type for Markov Decision Processes (MDPs).
#[derive(Clone, Debug, Default)]
pub struct Mdp;

impl ModelKind for Mdp {
    type Property = MDPProperty;
}

/// Concrete AST alias for PRISM DTMC models.
pub type DTMCAst = Ast<Dtmc>;
/// Concrete AST alias for PRISM MDP models.
pub type MDPAst = Ast<Mdp>;

impl<M: ModelKind + Default> Ast<M> {
    /// Wraps a parsed [`BasicAst`] with default model metadata and no properties.
    pub fn with_basic(basic: BasicAst) -> Self {
        Self {
            basic,
            model: M::default(),
            properties: Vec::new(),
        }
    }
}

impl<M: ModelKind> Deref for Ast<M> {
    type Target = BasicAst;

    fn deref(&self) -> &Self::Target {
        &self.basic
    }
}

impl<M: ModelKind> DerefMut for Ast<M> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.basic
    }
}

/// Shared declarations common to DTMC and MDP PRISM models.
#[derive(Clone, Debug)]
pub struct BasicAst {
    /// Module definitions (expanded in place during semantic analysis).
    pub modules: Vec<Module>,
    /// Global and property-file `const` declarations in source order.
    pub constants: Vec<(String, ConstDecl)>,
    /// Pending `module m2 = m1 [...] endmodule` declarations prior to expansion.
    pub renamed_modules: Vec<RenamedModule>,
    /// Named boolean state-formula `label` declarations.
    pub labels: Vec<LabelDecl>,
    // global vars
    // functions, etc.
}

/// Label declaration (`label "name" = expr;`).
#[derive(Clone, Debug)]
pub struct LabelDecl {
    /// Label identifier (without surrounding quotes).
    pub name: String,
    /// Boolean state expression defining the label.
    pub expr: Box<Expr>,
}

/// Global constant declaration (`const <type> name [= expr];`).
#[derive(Clone, Debug)]
pub struct ConstDecl {
    /// Declared constant type.
    pub const_type: ConstType,
    /// Optional initializer expression (`None` when supplied via `--const`).
    pub value: Option<Box<Expr>>,
}

/// Supported constant types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstType {
    /// Boolean constant (`const bool`).
    Bool,
    /// Signed integer constant (`const int`).
    Int,
    /// Floating-point constant (`const double`).
    Float,
}

/// PRISM module declaration.
#[derive(Clone, Debug)]
pub struct Module {
    /// Module identifier.
    pub name: String,
    /// Local state variables owned by this module.
    pub local_vars: Vec<VarDecl>,
    /// Guarded probabilistic commands belonging to this module.
    pub commands: Vec<Command>,
}

/// Local variable declaration.
#[derive(Clone, Debug)]
pub struct VarDecl {
    /// Variable identifier.
    pub name: String,
    /// Declared domain (`bool` or `[lo..hi]`).
    pub var_type: VarType,
    /// Initial value expression (defaults to `false` or `lo`).
    pub init: Box<Expr>,
}

/// Supported variable types.
#[derive(Clone, Debug)]
pub enum VarType {
    /// Inclusive bounded integer domain `[lo..hi]`.
    BoundedInt {
        /// Lower bound expression.
        lo: Box<Expr>,
        /// Upper bound expression.
        hi: Box<Expr>,
    },
    /// Boolean domain (`false` / `true`).
    Bool,
}

/// Guarded command (`[act] guard -> p1 : upd1 + ...;`).
#[derive(Clone, Debug)]
pub struct Command {
    /// Action label list (`[]` for unlabeled asynchronous commands, `[a]` for explicit actions).
    pub labels: Vec<String>,
    /// Boolean guard expression over current-state variables.
    pub guard: Box<Expr>,
    /// Probabilistic update branches.
    pub updates: Vec<ProbUpdate>,
}

/// One probabilistic branch of a command update.
#[derive(Clone, Debug)]
pub struct ProbUpdate {
    /// Branch probability expression.
    pub prob: Box<Expr>,
    /// Next-state assignment equations `(v' = expr)` for this branch.
    pub assignments: Vec<Box<Expr>>,
}

/// Expression language supported by the parser and symbolic translator.
#[derive(Clone, Debug)]
pub enum Expr {
    /// Boolean literal (`true` / `false`).
    BoolLit(bool),
    /// 32-bit signed integer literal.
    IntLit(i32),
    /// 64-bit floating-point literal.
    FloatLit(f64),

    /// Reference to a constant or current-state variable.
    Ident(String),
    /// Reference to a next-state variable (`x'`).
    PrimedIdent(String),
    /// Reference to a declared state label (`"name"`).
    LabelRef(String),

    /// Prefix unary operation (`!e`, `-e`).
    UnaryOp {
        /// Unary operator.
        op: UnOp,
        /// Operand expression.
        operand: Box<Expr>,
    },
    /// Infix binary operation.
    BinOp {
        /// Left-hand side expression.
        lhs: Box<Expr>,
        /// Binary operator.
        op: BinOp,
        /// Right-hand side expression.
        rhs: Box<Expr>,
    },
    /// Conditional ternary expression (`cond ? then_branch : else_branch`).
    Ternary {
        /// Boolean condition expression.
        cond: Box<Expr>,
        /// Expression evaluated when `cond` is true.
        then_branch: Box<Expr>,
        /// Expression evaluated when `cond` is false.
        else_branch: Box<Expr>,
    },
}

/// Unary operators.
#[derive(Clone, Debug)]
pub enum UnOp {
    /// Logical negation (`!`).
    Not,
    /// Arithmetic negation (`-`).
    Neg,
}

/// Binary operators.
#[derive(Clone, Debug)]
pub enum BinOp {
    /// Logical conjunction (`&`).
    And,
    /// Logical disjunction (`|`).
    Or,
    /// Equality (`=`).
    Eq,
    /// Inequality (`!=`).
    Neq,
    /// Strict less-than (`<`).
    Lt,
    /// Less-than-or-equal (`<=`).
    Leq,
    /// Strict greater-than (`>`).
    Gt,
    /// Greater-than-or-equal (`>=`).
    Geq,
    /// Addition (`+`).
    Plus,
    /// Subtraction (`-`).
    Minus,
    /// Multiplication (`*`).
    Mul,
    /// Division (`/`).
    Div,
}

/// Renamed module declaration (`module name = base [ old=new, ... ] endmodule`).
#[derive(Clone, Debug)]
pub struct RenamedModule {
    /// New module identifier.
    pub name: String,
    /// Name of the base module being cloned.
    pub base: String,
    /// Simultaneous `(from, to)` variable and action rename pairs.
    pub renames: Vec<(String, String)>,
}

/// Supported DTMC property query kinds.
#[derive(Clone, Debug)]
pub enum DTMCProperty {
    /// Numerical probability query (`P=? [psi]`).
    ProbQuery(PathFormula),
    /// Reward query (`R=? [psi]`, parsed but not yet evaluated).
    RewardQuery(PathFormula),
}

/// Supported MDP property query kinds.
#[derive(Clone, Debug)]
pub enum MDPProperty {
    /// Maximum probability query (`Pmax=? [psi]`).
    MaxProbQuery(PathFormula),
    /// Minimum probability query (`Pmin=? [psi]`).
    MinProbQuery(PathFormula),
    /// Maximum reward query (`Rmax=? [psi]`, parsed but not yet evaluated).
    MaxRewardQuery(PathFormula),
    /// Minimum reward query (`Rmin=? [psi]`, parsed but not yet evaluated).
    MinRewardQuery(PathFormula),
}

/// Supported PCTL path formulas for DTMC and MDP queries.
#[derive(Clone, Debug)]
pub enum PathFormula {
    /// Next-state formula (`X phi`).
    Next(Box<Expr>),
    /// Unbounded or step-bounded until (`phi1 U phi2`, `phi1 U<=k phi2`; `F` desugars with `lhs = true`).
    Until {
        /// Left-hand side state formula (`phi1`).
        lhs: Box<Expr>,
        /// Right-hand side target state formula (`phi2`).
        rhs: Box<Expr>,
        /// Optional inclusive step bound `k` (`< k` desugars to `<= (k - 1)`).
        bound: Option<Box<Expr>>,
    },
    /// Unbounded or step-bounded release (`phi1 R phi2`, `phi1 R<=k phi2`; `G` desugars with `lhs = false`).
    Release {
        /// Left-hand side release formula (`phi1`).
        lhs: Box<Expr>,
        /// Right-hand side invariant formula (`phi2`).
        rhs: Box<Expr>,
        /// Optional inclusive step bound `k` (`< k` desugars to `<= (k - 1)`).
        bound: Option<Box<Expr>>,
    },
}

impl std::fmt::Display for UnOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnOp::Not => write!(f, "!"),
            UnOp::Neg => write!(f, "-"),
        }
    }
}

impl std::fmt::Display for BinOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            BinOp::And => "&",
            BinOp::Or => "|",
            BinOp::Eq => "=",
            BinOp::Neq => "!=",
            BinOp::Lt => "<",
            BinOp::Leq => "<=",
            BinOp::Gt => ">",
            BinOp::Geq => ">=",
            BinOp::Plus => "+",
            BinOp::Minus => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
        };
        write!(f, "{s}")
    }
}

impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Expr::BoolLit(v) => write!(f, "{v}"),
            Expr::IntLit(v) => write!(f, "{v}"),
            Expr::FloatLit(v) => write!(f, "{v}"),
            Expr::Ident(name) => write!(f, "{name}"),
            Expr::PrimedIdent(name) => write!(f, "{name}'"),
            Expr::LabelRef(name) => write!(f, "\"{name}\""),
            Expr::UnaryOp { op, operand } => write!(f, "{}({})", op, operand),
            Expr::BinOp { lhs, op, rhs } => write!(f, "({} {} {})", lhs, op, rhs),
            Expr::Ternary {
                cond,
                then_branch,
                else_branch,
            } => write!(f, "({} ? {} : {})", cond, then_branch, else_branch),
        }
    }
}

impl std::fmt::Display for PathFormula {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathFormula::Next(phi) => write!(f, "X {}", phi),
            PathFormula::Until { lhs, rhs, bound } => {
                if matches!(lhs.as_ref(), Expr::BoolLit(true)) && bound.is_none() {
                    write!(f, "F {}", rhs)
                } else if matches!(lhs.as_ref(), Expr::BoolLit(true)) {
                    write!(f, "F<={} {}", bound.as_ref().expect("bounded case"), rhs)
                } else if let Some(k) = bound {
                    write!(f, "{} U<={} {}", lhs, k, rhs)
                } else {
                    write!(f, "{} U {}", lhs, rhs)
                }
            }
            PathFormula::Release { lhs, rhs, bound } => {
                if matches!(lhs.as_ref(), Expr::BoolLit(false)) && bound.is_none() {
                    write!(f, "G {}", rhs)
                } else if matches!(lhs.as_ref(), Expr::BoolLit(false)) {
                    write!(f, "G<={} {}", bound.as_ref().expect("bounded case"), rhs)
                } else if let Some(k) = bound {
                    write!(f, "{} R<={} {}", lhs, k, rhs)
                } else {
                    write!(f, "{} R {}", lhs, rhs)
                }
            }
        }
    }
}

impl std::fmt::Display for DTMCProperty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DTMCProperty::ProbQuery(path) => write!(f, "P=? [{}]", path),
            DTMCProperty::RewardQuery(path) => write!(f, "R=? [{}]", path),
        }
    }
}

impl std::fmt::Display for MDPProperty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MDPProperty::MaxProbQuery(path) => write!(f, "Pmax=? [{}]", path),
            MDPProperty::MinProbQuery(path) => write!(f, "Pmin=? [{}]", path),
            MDPProperty::MaxRewardQuery(path) => write!(f, "Rmax=? [{}]", path),
            MDPProperty::MinRewardQuery(path) => write!(f, "Rmin=? [{}]", path),
        }
    }
}
