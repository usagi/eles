//! Algebraic boolean expression AST (`Expr<L>`), constant folding & partial evaluation,
//! algebraic simplification, cost-based short-circuit predicate pushdown, and NNF / DNF normalizers.

use alloc::{boxed::Box, string::String, vec, vec::Vec};

use crate::{
	Span, SyntaxError, SyntaxErrorKind,
	tokenize::{OpKind, RawToken, SpannedToken},
	vm::CompiledExpr,
};

/// Signed leaf literal (`literal` or `!literal`) appearing inside a [`Dnf`] clause.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SignedLiteral<L = String> {
	/// `true` for a positive literal (`A`), `false` for a negated literal (`!A`).
	pub positive: bool,
	/// Underlying domain literal.
	pub literal: L,
}

/// Disjunctive Normal Form (`OR` of `AND` conjunctions) produced by [`Expr::try_to_dnf`] / [`Expr::to_dnf`].
///
/// - An empty `clauses` vector represents logical **`false`** (unsatisfiable / contradiction).
/// - A single empty conjunction (`vec![vec![]]`) represents logical **`true`** (tautology).
/// - Otherwise, the formula holds iff **at least one** clause has **all** of its [`SignedLiteral`]s satisfied.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Dnf<L = String> {
	/// Disjunction (`OR`) of conjunction (`AND`) clauses.
	pub clauses: Vec<Vec<SignedLiteral<L>>>,
}

impl<L> Dnf<L> {
	/// Returns `true` if this DNF has zero satisfiable clauses (statically `false`).
	#[inline]
	#[must_use]
	pub fn is_unsatisfiable(&self) -> bool {
		self.clauses.is_empty()
	}

	/// Returns `true` if this DNF contains an unconditional empty `AND` clause (statically `true`).
	#[inline]
	#[must_use]
	pub fn is_tautology(&self) -> bool {
		self.clauses.iter().any(Vec::is_empty)
	}

	/// Evaluates this DNF with short-circuiting across clauses (`OR`) and literals (`AND`).
	#[must_use]
	pub fn eval_infallible<F>(&self, mut eval_literal: F) -> bool
	where
		F: FnMut(&L) -> bool,
	{
		self.clauses.iter().any(|clause| {
			clause.iter().all(|item| {
				let val = eval_literal(&item.literal);
				if item.positive { val } else { !val }
			})
		})
	}
}

/// Algebraic boolean expression tree parameterized over the leaf literal type `L` (defaults to [`String`]).
///
/// Operator precedence follows standard Boolean algebra:
/// 1. Parentheses (`(( ... ))` or `( ... )`)
/// 2. Unary prefix `NOT` (`!!` / `NOT` / `-`, right-associative)
/// 3. `AND` (`&&` / `AND`, left-associative, short-circuiting)
/// 4. `XOR` (`^^` / `XOR`, left-associative)
/// 5. `OR` (`||` / `OR`, left-associative, short-circuiting)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Expr<L = String> {
	/// Constant boolean (`true` or `false`), produced by algebraic simplification or [`Self::partial_eval`].
	Const(bool),
	/// Leaf domain predicate or literal value.
	Literal(L),
	/// Logical negation (`!inner`).
	Not(Box<Self>),
	/// Short-circuiting logical conjunction (`lhs && rhs`).
	And(Box<Self>, Box<Self>),
	/// Logical exclusive-OR (`lhs ^ rhs`).
	Xor(Box<Self>, Box<Self>),
	/// Short-circuiting logical disjunction (`lhs || rhs`).
	Or(Box<Self>, Box<Self>),
}

impl<L> Expr<L> {
	/// Compiles this AST into a flat, non-recursive, jump-threaded [`CompiledExpr<L>`] Bytecode VM
	/// for maximum cache locality, zero recursion depth limits, and 64-row bitmask evaluation.
	#[must_use]
	pub fn into_vm(self) -> CompiledExpr<L> {
		CompiledExpr::from_expr(self)
	}

	/// Short-circuiting fallible evaluation of this expression tree.
	///
	/// # Errors
	///
	/// Propagates the first `Err(E)` returned by `eval_literal`.
	pub fn eval<F, E>(&self, mut eval_literal: F) -> Result<bool, E>
	where
		F: FnMut(&L) -> Result<bool, E>,
	{
		self.eval_ref(&mut eval_literal)
	}

	fn eval_ref<F, E>(&self, eval_literal: &mut F) -> Result<bool, E>
	where
		F: FnMut(&L) -> Result<bool, E>,
	{
		match self {
			Self::Const(b) => Ok(*b),
			Self::Literal(lit) => eval_literal(lit),
			Self::Not(inner) => Ok(!inner.eval_ref(eval_literal)?),
			Self::And(lhs, rhs) => {
				if !lhs.eval_ref(eval_literal)? {
					return Ok(false);
				}
				rhs.eval_ref(eval_literal)
			}
			Self::Xor(lhs, rhs) => Ok(lhs.eval_ref(eval_literal)? ^ rhs.eval_ref(eval_literal)?),
			Self::Or(lhs, rhs) => {
				if lhs.eval_ref(eval_literal)? {
					return Ok(true);
				}
				rhs.eval_ref(eval_literal)
			}
		}
	}

	/// Short-circuiting infallible evaluation of this expression tree.
	#[must_use]
	pub fn eval_infallible<F>(&self, mut eval_literal: F) -> bool
	where
		F: FnMut(&L) -> bool,
	{
		self.eval_infallible_ref(&mut eval_literal)
	}

	fn eval_infallible_ref<F>(&self, eval_literal: &mut F) -> bool
	where
		F: FnMut(&L) -> bool,
	{
		match self {
			Self::Const(b) => *b,
			Self::Literal(lit) => eval_literal(lit),
			Self::Not(inner) => !inner.eval_infallible_ref(eval_literal),
			Self::And(lhs, rhs) => lhs.eval_infallible_ref(eval_literal) && rhs.eval_infallible_ref(eval_literal),
			Self::Xor(lhs, rhs) => lhs.eval_infallible_ref(eval_literal) ^ rhs.eval_infallible_ref(eval_literal),
			Self::Or(lhs, rhs) => lhs.eval_infallible_ref(eval_literal) || rhs.eval_infallible_ref(eval_literal),
		}
	}

	/// Bit-parallel 64-row evaluation: evaluates **64 records simultaneously** using 64-bit masks (`bit i` = row `i`).
	///
	/// Short-circuits `And` when all 64 lanes are `0` (`lhs == 0`) and `Or` when all 64 lanes are `1` (`lhs == u64::MAX`).
	#[must_use]
	pub fn eval_mask_u64<F>(&self, mut eval_literal_mask: F) -> u64
	where
		F: FnMut(&L) -> u64,
	{
		self.eval_mask_u64_ref(&mut eval_literal_mask)
	}

	fn eval_mask_u64_ref<F>(&self, eval_literal_mask: &mut F) -> u64
	where
		F: FnMut(&L) -> u64,
	{
		match self {
			Self::Const(true) => u64::MAX,
			Self::Const(false) => 0,
			Self::Literal(lit) => eval_literal_mask(lit),
			Self::Not(inner) => !inner.eval_mask_u64_ref(eval_literal_mask),
			Self::And(lhs, rhs) => {
				let l = lhs.eval_mask_u64_ref(eval_literal_mask);
				if l == 0 { 0 } else { l & rhs.eval_mask_u64_ref(eval_literal_mask) }
			}
			Self::Xor(lhs, rhs) => lhs.eval_mask_u64_ref(eval_literal_mask) ^ rhs.eval_mask_u64_ref(eval_literal_mask),
			Self::Or(lhs, rhs) => {
				let l = lhs.eval_mask_u64_ref(eval_literal_mask);
				if l == u64::MAX {
					u64::MAX
				} else {
					l | rhs.eval_mask_u64_ref(eval_literal_mask)
				}
			}
		}
	}

	/// Transforms every leaf literal `L` into `M` using an infallible closure.
	#[must_use]
	pub fn map_literals<M, F>(self, mut map_fn: F) -> Expr<M>
	where
		F: FnMut(L) -> M,
	{
		self.map_literals_ref(&mut map_fn)
	}

	fn map_literals_ref<M, F>(self, map_fn: &mut F) -> Expr<M>
	where
		F: FnMut(L) -> M,
	{
		match self {
			Self::Const(b) => Expr::Const(b),
			Self::Literal(lit) => Expr::Literal(map_fn(lit)),
			Self::Not(inner) => Expr::Not(Box::new(inner.map_literals_ref(map_fn))),
			Self::And(lhs, rhs) => Expr::And(Box::new(lhs.map_literals_ref(map_fn)), Box::new(rhs.map_literals_ref(map_fn))),
			Self::Xor(lhs, rhs) => Expr::Xor(Box::new(lhs.map_literals_ref(map_fn)), Box::new(rhs.map_literals_ref(map_fn))),
			Self::Or(lhs, rhs) => Expr::Or(Box::new(lhs.map_literals_ref(map_fn)), Box::new(rhs.map_literals_ref(map_fn))),
		}
	}

	/// Transforms every leaf literal `L` into `M` using a fallible parser closure.
	///
	/// # Errors
	///
	/// Propagates the first `Err(E)` returned by `try_map_fn`.
	pub fn try_map_literals<M, E, F>(self, mut try_map_fn: F) -> Result<Expr<M>, E>
	where
		F: FnMut(L) -> Result<M, E>,
	{
		self.try_map_literals_ref(&mut try_map_fn)
	}

	fn try_map_literals_ref<M, E, F>(self, try_map_fn: &mut F) -> Result<Expr<M>, E>
	where
		F: FnMut(L) -> Result<M, E>,
	{
		match self {
			Self::Const(b) => Ok(Expr::Const(b)),
			Self::Literal(lit) => Ok(Expr::Literal(try_map_fn(lit)?)),
			Self::Not(inner) => Ok(Expr::Not(Box::new(inner.try_map_literals_ref(try_map_fn)?))),
			Self::And(lhs, rhs) => Ok(Expr::And(
				Box::new(lhs.try_map_literals_ref(try_map_fn)?),
				Box::new(rhs.try_map_literals_ref(try_map_fn)?),
			)),
			Self::Xor(lhs, rhs) => Ok(Expr::Xor(
				Box::new(lhs.try_map_literals_ref(try_map_fn)?),
				Box::new(rhs.try_map_literals_ref(try_map_fn)?),
			)),
			Self::Or(lhs, rhs) => Ok(Expr::Or(
				Box::new(lhs.try_map_literals_ref(try_map_fn)?),
				Box::new(rhs.try_map_literals_ref(try_map_fn)?),
			)),
		}
	}

	/// Substitutes statically known leaf predicates (`Some(true)` / `Some(false)`) and folds constants to prune
	/// unreachable branches ahead of bulk evaluation.
	#[must_use]
	pub fn partial_eval<F>(self, mut known: F) -> Self
	where
		F: FnMut(&L) -> Option<bool>,
	{
		self.partial_eval_ref(&mut known)
	}

	fn partial_eval_ref<F>(self, known: &mut F) -> Self
	where
		F: FnMut(&L) -> Option<bool>,
	{
		match self {
			Self::Const(b) => Self::Const(b),
			Self::Literal(lit) => match known(&lit) {
				Some(b) => Self::Const(b),
				None => Self::Literal(lit),
			},
			Self::Not(inner) => match inner.partial_eval_ref(known) {
				Self::Const(b) => Self::Const(!b),
				Self::Not(double) => *double,
				other => Self::Not(Box::new(other)),
			},
			Self::And(lhs, rhs) => {
				let l = lhs.partial_eval_ref(known);
				if matches!(l, Self::Const(false)) {
					return Self::Const(false);
				}
				let r = rhs.partial_eval_ref(known);
				match (l, r) {
					(Self::Const(true), x) | (x, Self::Const(true)) => x,
					(_, Self::Const(false)) => Self::Const(false),
					(l, r) => Self::And(Box::new(l), Box::new(r)),
				}
			}
			Self::Or(lhs, rhs) => {
				let l = lhs.partial_eval_ref(known);
				if matches!(l, Self::Const(true)) {
					return Self::Const(true);
				}
				let r = rhs.partial_eval_ref(known);
				match (l, r) {
					(Self::Const(false), x) | (x, Self::Const(false)) => x,
					(_, Self::Const(true)) => Self::Const(true),
					(l, r) => Self::Or(Box::new(l), Box::new(r)),
				}
			}
			Self::Xor(lhs, rhs) => {
				let l = lhs.partial_eval_ref(known);
				let r = rhs.partial_eval_ref(known);
				match (l, r) {
					(Self::Const(a), Self::Const(b)) => Self::Const(a ^ b),
					(Self::Const(false), x) | (x, Self::Const(false)) => x,
					(Self::Const(true), x) | (x, Self::Const(true)) => fold_not_const(x),
					(l, r) => Self::Xor(Box::new(l), Box::new(r)),
				}
			}
		}
	}

	/// Cost-based predicate pushdown: flattens associative `AND` and `OR` chains and reorders commutative operands
	/// in ascending order of estimated evaluation cost (`cost_fn(&L)`), ensuring fast `O(1)` predicates run first
	/// and short-circuit expensive regex / database / I/O predicates.
	///
	/// Note: only reorder commutative `AND`/`OR` operands when leaf evaluation is pure or when you specifically want
	/// cheapest-first short-circuiting.
	#[must_use]
	pub fn optimize_by_cost<F>(self, mut cost_fn: F) -> Self
	where
		F: FnMut(&L) -> u64,
	{
		self.optimize_by_cost_with_score(&mut cost_fn).0
	}

	fn optimize_by_cost_with_score<F>(self, cost_fn: &mut F) -> (Self, u64)
	where
		F: FnMut(&L) -> u64,
	{
		match self {
			Self::Const(b) => (Self::Const(b), 0),
			Self::Literal(lit) => {
				let c = cost_fn(&lit);
				(Self::Literal(lit), c)
			}
			Self::Not(inner) => {
				let (opt, c) = inner.optimize_by_cost_with_score(cost_fn);
				(Self::Not(Box::new(opt)), c)
			}
			Self::Xor(lhs, rhs) => {
				let (l, cl) = lhs.optimize_by_cost_with_score(cost_fn);
				let (r, cr) = rhs.optimize_by_cost_with_score(cost_fn);
				if cr < cl {
					(Self::Xor(Box::new(r), Box::new(l)), cl.saturating_add(cr))
				} else {
					(Self::Xor(Box::new(l), Box::new(r)), cl.saturating_add(cr))
				}
			}
			Self::And(lhs, rhs) => {
				let mut items = Vec::new();
				collect_and_terms(*lhs, &mut items);
				collect_and_terms(*rhs, &mut items);
				let mut scored: Vec<(Self, u64)> = items.into_iter().map(|e| e.optimize_by_cost_with_score(cost_fn)).collect();
				scored.sort_by_key(|(_, c)| *c);
				let total_cost = scored.iter().fold(0_u64, |acc, (_, c)| acc.saturating_add(*c));
				let mut iter = scored.into_iter().map(|(e, _)| e);
				let first = iter.next().expect("at least 2 terms");
				let rebuilt = iter.fold(first, |acc, next| Self::And(Box::new(acc), Box::new(next)));
				(rebuilt, total_cost)
			}
			Self::Or(lhs, rhs) => {
				let mut items = Vec::new();
				collect_or_terms(*lhs, &mut items);
				collect_or_terms(*rhs, &mut items);
				let mut scored: Vec<(Self, u64)> = items.into_iter().map(|e| e.optimize_by_cost_with_score(cost_fn)).collect();
				scored.sort_by_key(|(_, c)| *c);
				let total_cost = scored.iter().fold(0_u64, |acc, (_, c)| acc.saturating_add(*c));
				let mut iter = scored.into_iter().map(|(e, _)| e);
				let first = iter.next().expect("at least 2 terms");
				let rebuilt = iter.fold(first, |acc, next| Self::Or(Box::new(acc), Box::new(next)));
				(rebuilt, total_cost)
			}
		}
	}

	/// Collects references to all leaf literals in left-to-right tree order.
	#[must_use]
	pub fn literals(&self) -> Vec<&L> {
		let mut out = Vec::new();
		self.collect_literals(&mut out);
		out
	}

	fn collect_literals<'a>(&'a self, out: &mut Vec<&'a L>) {
		match self {
			Self::Const(_) => {}
			Self::Literal(lit) => out.push(lit),
			Self::Not(inner) => inner.collect_literals(out),
			Self::And(lhs, rhs) | Self::Xor(lhs, rhs) | Self::Or(lhs, rhs) => {
				lhs.collect_literals(out);
				rhs.collect_literals(out);
			}
		}
	}
}

impl<L: PartialEq> Expr<L> {
	/// Algebraically simplifies this boolean expression using Boolean identities:
	/// - Constant folding (`!true -> false`, `false && X -> false`, `true || X -> true`, etc.)
	/// - Double negation elimination (`!!X -> X`)
	/// - Idempotence (`X && X -> X`, `X || X -> X`, `X ^ X -> false`)
	/// - Complement / annihilation (`X && !X -> false`, `X || !X -> true`, `X ^ !X -> true`)
	/// - Absorption (`X && (X || Y) -> X`, `X || (X && Y) -> X`, `X && (!X || Y) -> X && Y`, `X || (!X && Y) -> X || Y`)
	#[must_use]
	pub fn simplify(self) -> Self {
		match self {
			Self::Const(b) => Self::Const(b),
			Self::Literal(l) => Self::Literal(l),
			Self::Not(inner) => simplify_not(inner.simplify()),
			Self::And(lhs, rhs) => simplify_and(lhs.simplify(), rhs.simplify()),
			Self::Or(lhs, rhs) => simplify_or(lhs.simplify(), rhs.simplify()),
			Self::Xor(lhs, rhs) => simplify_xor(lhs.simplify(), rhs.simplify()),
		}
	}
}

impl<L: Clone> Expr<L> {
	/// Converts this expression into **Negation Normal Form (NNF)**:
	/// - Expands `XOR` (`A ^ B -> (A && !B) || (!A && B)`)
	/// - Pushes all `NOT` operators inward to leaves via De Morgan's laws (`!(A && B) -> !A || !B`, `!(A || B) -> !A && !B`)
	/// - Eliminates double negations (`!!A -> A`) and negates constants (`!true -> false`).
	#[must_use]
	pub fn to_nnf(&self) -> Self {
		self.to_nnf_polarity(true)
	}

	fn to_nnf_polarity(&self, positive: bool) -> Self {
		match self {
			Self::Const(b) => Self::Const(if positive { *b } else { !*b }),
			Self::Literal(l) => {
				if positive {
					Self::Literal(l.clone())
				} else {
					Self::Not(Box::new(Self::Literal(l.clone())))
				}
			}
			Self::Not(inner) => inner.to_nnf_polarity(!positive),
			Self::And(lhs, rhs) => {
				if positive {
					Self::And(Box::new(lhs.to_nnf_polarity(true)), Box::new(rhs.to_nnf_polarity(true)))
				} else {
					Self::Or(Box::new(lhs.to_nnf_polarity(false)), Box::new(rhs.to_nnf_polarity(false)))
				}
			}
			Self::Or(lhs, rhs) => {
				if positive {
					Self::Or(Box::new(lhs.to_nnf_polarity(true)), Box::new(rhs.to_nnf_polarity(true)))
				} else {
					Self::And(Box::new(lhs.to_nnf_polarity(false)), Box::new(rhs.to_nnf_polarity(false)))
				}
			}
			Self::Xor(lhs, rhs) => {
				if positive {
					// A ^ B == (A && !B) || (!A && B)
					let left_branch = Self::And(Box::new(lhs.to_nnf_polarity(true)), Box::new(rhs.to_nnf_polarity(false)));
					let right_branch = Self::And(Box::new(lhs.to_nnf_polarity(false)), Box::new(rhs.to_nnf_polarity(true)));
					Self::Or(Box::new(left_branch), Box::new(right_branch))
				} else {
					// !(A ^ B) == (A && B) || (!A && !B)
					let both_true = Self::And(Box::new(lhs.to_nnf_polarity(true)), Box::new(rhs.to_nnf_polarity(true)));
					let both_false = Self::And(Box::new(lhs.to_nnf_polarity(false)), Box::new(rhs.to_nnf_polarity(false)));
					Self::Or(Box::new(both_true), Box::new(both_false))
				}
			}
		}
	}
}

impl<L: Clone + PartialEq> Expr<L> {
	/// Expands this expression into **Disjunctive Normal Form ([`Dnf`])** (`OR` of `AND` clauses),
	/// pruning contradictory clauses (`A && !A`) and deduplicating literals within each clause.
	///
	/// Uses a default safety cap of `4,096` clauses; use [`Self::try_to_dnf`] to specify a custom cap.
	///
	/// # Panics
	///
	/// Panics only if expansion exceeds `4,096` DNF clauses; use [`Self::try_to_dnf`] for fallible conversion.
	#[must_use]
	pub fn to_dnf(&self) -> Dnf<L> {
		self.try_to_dnf(4_096)
			.expect("DNF expansion exceeded 4,096 clauses; call `try_to_dnf` with a custom bound")
	}

	/// Fallible conversion to **Disjunctive Normal Form ([`Dnf`])** bounded by `max_clauses` to prevent
	/// exponential blowup on pathological deep `AND`-over-`OR` / `XOR` formulas.
	///
	/// Returns `None` if intermediate or final clause count exceeds `max_clauses`.
	#[must_use]
	pub fn try_to_dnf(&self, max_clauses: usize) -> Option<Dnf<L>> {
		let nnf = self.clone().simplify().to_nnf();
		let clauses = nnf_to_dnf_clauses(&nnf, max_clauses)?;
		Some(Dnf { clauses })
	}
}

fn nnf_to_dnf_clauses<L: Clone + PartialEq>(nnf: &Expr<L>, max_clauses: usize) -> Option<Vec<Vec<SignedLiteral<L>>>> {
	match nnf {
		Expr::Const(false) => Some(Vec::new()),
		Expr::Const(true) => Some(vec![Vec::new()]),
		Expr::Literal(lit) => Some(vec![vec![SignedLiteral {
			positive: true,
			literal: lit.clone(),
		}]]),
		Expr::Not(inner) => match inner.as_ref() {
			Expr::Literal(lit) => Some(vec![vec![SignedLiteral {
				positive: false,
				literal: lit.clone(),
			}]]),
			Expr::Const(b) => nnf_to_dnf_clauses(&Expr::Const(!*b), max_clauses),
			other => nnf_to_dnf_clauses(&other.to_nnf_polarity(false), max_clauses),
		},
		Expr::Or(lhs, rhs) => {
			let mut left = nnf_to_dnf_clauses(lhs, max_clauses)?;
			let right = nnf_to_dnf_clauses(rhs, max_clauses)?;
			for clause in right {
				if !left.contains(&clause) {
					left.push(clause);
					if left.len() > max_clauses {
						return None;
					}
				}
			}
			// If any clause is empty (`true`), the entire disjunction collapses to tautology `[[]]`:
			if left.iter().any(Vec::is_empty) {
				return Some(vec![Vec::new()]);
			}
			Some(left)
		}
		Expr::And(lhs, rhs) => {
			let left = nnf_to_dnf_clauses(lhs, max_clauses)?;
			let right = nnf_to_dnf_clauses(rhs, max_clauses)?;
			if left.is_empty() || right.is_empty() {
				return Some(Vec::new());
			}
			let mut product = Vec::new();
			for lc in &left {
				for rc in &right {
					if let Some(merged) = merge_conjunction_clause(lc, rc)
						&& !product.contains(&merged)
					{
						product.push(merged);
						if product.len() > max_clauses {
							return None;
						}
					}
				}
			}
			if product.iter().any(Vec::is_empty) {
				return Some(vec![Vec::new()]);
			}
			Some(product)
		}
		Expr::Xor(_, _) => nnf_to_dnf_clauses(&nnf.to_nnf(), max_clauses),
	}
}

/// Merges two `AND` clauses, deduplicating identical literals and returning `None` if a contradiction (`A` and `!A`) occurs.
fn merge_conjunction_clause<L: Clone + PartialEq>(a: &[SignedLiteral<L>], b: &[SignedLiteral<L>]) -> Option<Vec<SignedLiteral<L>>> {
	let mut merged: Vec<SignedLiteral<L>> = a.to_vec();
	for item in b {
		if merged
			.iter()
			.any(|existing| existing.literal == item.literal && existing.positive != item.positive)
		{
			return None; // Contradiction: `X && !X == false`
		}
		if !merged.contains(item) {
			merged.push(item.clone());
		}
	}
	Some(merged)
}

fn fold_not_const<L>(expr: Expr<L>) -> Expr<L> {
	match expr {
		Expr::Const(b) => Expr::Const(!b),
		Expr::Not(inner) => *inner,
		other => Expr::Not(Box::new(other)),
	}
}

fn collect_and_terms<L>(expr: Expr<L>, out: &mut Vec<Expr<L>>) {
	match expr {
		Expr::And(l, r) => {
			collect_and_terms(*l, out);
			collect_and_terms(*r, out);
		}
		other => out.push(other),
	}
}

fn collect_or_terms<L>(expr: Expr<L>, out: &mut Vec<Expr<L>>) {
	match expr {
		Expr::Or(l, r) => {
			collect_or_terms(*l, out);
			collect_or_terms(*r, out);
		}
		other => out.push(other),
	}
}

fn is_negation_of<L: PartialEq>(a: &Expr<L>, b: &Expr<L>) -> bool {
	matches!(a, Expr::Not(inner) if inner.as_ref() == b) || matches!(b, Expr::Not(inner) if inner.as_ref() == a)
}

fn simplify_not<L>(inner: Expr<L>) -> Expr<L> {
	match inner {
		Expr::Const(b) => Expr::Const(!b),
		Expr::Not(double) => *double,
		other => Expr::Not(Box::new(other)),
	}
}

fn simplify_and<L: PartialEq>(lhs: Expr<L>, rhs: Expr<L>) -> Expr<L> {
	match (&lhs, &rhs) {
		(Expr::Const(false), _) | (_, Expr::Const(false)) => return Expr::Const(false),
		(Expr::Const(true), _) => return rhs,
		(_, Expr::Const(true)) => return lhs,
		_ => {}
	}
	if lhs == rhs {
		return lhs;
	}
	if is_negation_of(&lhs, &rhs) {
		return Expr::Const(false);
	}
	// Absorption: X && (X || Y) -> X, X && (!X || Y) -> X && Y
	if let Expr::Or(or_l, or_r) = rhs {
		if lhs == *or_l || lhs == *or_r {
			return lhs;
		}
		if is_negation_of(&lhs, &or_l) {
			return simplify_and(lhs, *or_r);
		}
		if is_negation_of(&lhs, &or_r) {
			return simplify_and(lhs, *or_l);
		}
		return Expr::And(Box::new(lhs), Box::new(Expr::Or(or_l, or_r)));
	}
	if let Expr::Or(or_l, or_r) = lhs {
		if rhs == *or_l || rhs == *or_r {
			return rhs;
		}
		if is_negation_of(&rhs, &or_l) {
			return simplify_and(*or_r, rhs);
		}
		if is_negation_of(&rhs, &or_r) {
			return simplify_and(*or_l, rhs);
		}
		return Expr::And(Box::new(Expr::Or(or_l, or_r)), Box::new(rhs));
	}
	Expr::And(Box::new(lhs), Box::new(rhs))
}

fn simplify_or<L: PartialEq>(lhs: Expr<L>, rhs: Expr<L>) -> Expr<L> {
	match (&lhs, &rhs) {
		(Expr::Const(true), _) | (_, Expr::Const(true)) => return Expr::Const(true),
		(Expr::Const(false), _) => return rhs,
		(_, Expr::Const(false)) => return lhs,
		_ => {}
	}
	if lhs == rhs {
		return lhs;
	}
	if is_negation_of(&lhs, &rhs) {
		return Expr::Const(true);
	}
	// Absorption: X || (X && Y) -> X, X || (!X && Y) -> X || Y
	if let Expr::And(and_l, and_r) = rhs {
		if lhs == *and_l || lhs == *and_r {
			return lhs;
		}
		if is_negation_of(&lhs, &and_l) {
			return simplify_or(lhs, *and_r);
		}
		if is_negation_of(&lhs, &and_r) {
			return simplify_or(lhs, *and_l);
		}
		return Expr::Or(Box::new(lhs), Box::new(Expr::And(and_l, and_r)));
	}
	if let Expr::And(and_l, and_r) = lhs {
		if rhs == *and_l || rhs == *and_r {
			return rhs;
		}
		if is_negation_of(&rhs, &and_l) {
			return simplify_or(*and_r, rhs);
		}
		if is_negation_of(&rhs, &and_r) {
			return simplify_or(*and_l, rhs);
		}
		return Expr::Or(Box::new(Expr::And(and_l, and_r)), Box::new(rhs));
	}
	Expr::Or(Box::new(lhs), Box::new(rhs))
}

fn simplify_xor<L: PartialEq>(lhs: Expr<L>, rhs: Expr<L>) -> Expr<L> {
	match (lhs, rhs) {
		(Expr::Const(a), Expr::Const(b)) => Expr::Const(a ^ b),
		(Expr::Const(false), x) | (x, Expr::Const(false)) => x,
		(Expr::Const(true), x) | (x, Expr::Const(true)) => simplify_not(x),
		(l, r) if l == r => Expr::Const(false),
		(l, r) if is_negation_of(&l, &r) => Expr::Const(true),
		(l, r) => Expr::Xor(Box::new(l), Box::new(r)),
	}
}

/// Non-recursive heap-stack parser converting span-annotated tokens into an [`Expr<String>`] AST.
///
/// Because both operator stack and operand stack reside on the heap (`Vec`), deeply nested expressions
/// do not risk overflowing the call stack during parsing.
pub(crate) fn parse_tokens_to_expr(tokens: Vec<SpannedToken<'_>>, input_len: usize) -> Result<Expr<String>, SyntaxError> {
	if tokens.is_empty() {
		return Ok(Expr::Literal(String::new()));
	}

	let mut ops: Vec<(OpKind, Span)> = Vec::new();
	let mut values: Vec<Expr<String>> = Vec::new();
	let mut expecting_operand = true;
	let mut last_span = Span::new(0, 0);

	for tok in tokens {
		last_span = tok.span;
		match tok.kind {
			RawToken::Literal(cow) => {
				if !expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, tok.span));
				}
				values.push(Expr::Literal(cow.into_owned()));
				expecting_operand = false;
			}
			RawToken::Op(OpKind::OpenParen) => {
				if !expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, tok.span));
				}
				ops.push((OpKind::OpenParen, tok.span));
				expecting_operand = true;
			}
			RawToken::Op(OpKind::Not) => {
				if !expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, tok.span));
				}
				// Right-associative unary prefix: push directly without popping existing `Not`!
				ops.push((OpKind::Not, tok.span));
			}
			RawToken::Op(OpKind::CloseParen) => {
				if expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::MissingOperand, tok.span));
				}
				let mut found_open = false;
				while let Some((top_op, op_span)) = ops.pop() {
					if top_op == OpKind::OpenParen {
						found_open = true;
						break;
					}
					apply_op_to_expr_stack(top_op, op_span, &mut values)?;
				}
				if !found_open {
					return Err(SyntaxError::new(SyntaxErrorKind::UnmatchedCloseParen, tok.span));
				}
				expecting_operand = false;
			}
			RawToken::Op(bin_op @ (OpKind::And | OpKind::Xor | OpKind::Or)) => {
				if expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::MissingOperand, tok.span));
				}
				let prec = precedence(bin_op);
				while let Some(&(top_op, op_span)) = ops.last() {
					if top_op == OpKind::OpenParen || precedence(top_op) < prec {
						break;
					}
					let _ = ops.pop();
					apply_op_to_expr_stack(top_op, op_span, &mut values)?;
				}
				ops.push((bin_op, tok.span));
				expecting_operand = true;
			}
		}
	}

	if expecting_operand {
		let err_span = if last_span.end > 0 {
			last_span
		} else {
			Span::new(input_len, input_len)
		};
		return Err(SyntaxError::new(SyntaxErrorKind::MissingOperand, err_span));
	}

	while let Some((top_op, op_span)) = ops.pop() {
		if top_op == OpKind::OpenParen {
			return Err(SyntaxError::new(SyntaxErrorKind::UnmatchedOpenParen, op_span));
		}
		apply_op_to_expr_stack(top_op, op_span, &mut values)?;
	}

	if values.len() != 1 {
		return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, last_span));
	}
	Ok(values.pop().unwrap())
}

const fn precedence(op: OpKind) -> u8 {
	match op {
		OpKind::Not => 40,
		OpKind::And => 30,
		OpKind::Xor => 20,
		OpKind::Or => 10,
		OpKind::OpenParen | OpKind::CloseParen => 0,
	}
}

fn apply_op_to_expr_stack(op: OpKind, span: Span, values: &mut Vec<Expr<String>>) -> Result<(), SyntaxError> {
	match op {
		OpKind::Not => {
			let inner = values.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
			values.push(Expr::Not(Box::new(inner)));
			Ok(())
		}
		OpKind::And | OpKind::Xor | OpKind::Or => {
			let rhs = values.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
			let lhs = values.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
			let combined = match op {
				OpKind::And => Expr::And(Box::new(lhs), Box::new(rhs)),
				OpKind::Xor => Expr::Xor(Box::new(lhs), Box::new(rhs)),
				OpKind::Or => Expr::Or(Box::new(lhs), Box::new(rhs)),
				_ => unreachable!(),
			};
			values.push(combined);
			Ok(())
		}
		OpKind::OpenParen | OpKind::CloseParen => Err(SyntaxError::new(SyntaxErrorKind::UnmatchedOpenParen, span)),
	}
}
