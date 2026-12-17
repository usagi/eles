//! Data-oriented contiguous flat jump-threaded Bytecode VM ([`CompiledExpr<L>`]).
//!
//! - **Zero recursion**: both compilation (direct arena Shunting-Yard + iterative jump emission) and evaluation
//!   (`while pc < code.len()`) use flat heap vectors, safely handling 50,000+ levels of nesting without stack overflow.
//! - **`O(1)` short-circuiting**: `And` and `Or` encode direct forward jump target PCs (`AndShortCircuit(skip_pc)`,
//!   `OrShortCircuit(skip_pc)`), leaping straight past unevaluated subtrees in a single index assignment.
//! - **64-row bit-parallel execution (`eval_mask_u64`)**: executes the exact same flat bytecode 64 rows at a time
//!   using `u64` bitwise instructions, short-circuiting whenever all 64 lanes become `0` (`And`) or `u64::MAX` (`Or`).

use alloc::{borrow::Cow, vec::Vec};

use crate::{
	Expr, Span, SyntaxError, SyntaxErrorKind,
	tokenize::{OpKind, RawToken, SpannedToken},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Instr {
	LoadConst(bool),
	EvalLiteral(u32),
	Invert,
	/// Scalar: if `!acc`, `pc = skip_pc` (leaving `acc = false`).
	/// Bitmask: if `acc == 0`, `pc = skip_pc` (leaving `acc = 0`); else pushes `acc` onto mask stack.
	AndShortCircuit {
		skip_pc: u32,
	},
	/// Scalar: no-op (`true && rhs == rhs`, already in `acc`).
	/// Bitmask: `acc &= mask_stack.pop()`.
	AndJoinMask,
	/// Scalar: if `acc`, `pc = skip_pc` (leaving `acc = true`).
	/// Bitmask: if `acc == u64::MAX`, `pc = skip_pc` (leaving `acc = u64::MAX`); else pushes `acc` onto mask stack.
	OrShortCircuit {
		skip_pc: u32,
	},
	/// Scalar: no-op (`false || rhs == rhs`, already in `acc`).
	/// Bitmask: `acc |= mask_stack.pop()`.
	OrJoinMask,
	/// Pushes `acc` onto the XOR value stack before evaluating RHS.
	PushXorLhs,
	/// Pops saved LHS from the XOR value stack and computes `acc ^= lhs`.
	XorPop,
}

/// Contiguous, cache-friendly, jump-threaded compiled boolean bytecode program.
///
/// - Holds all instructions in a single `Vec<Instr>` and all leaf literals in a single `Vec<L>`.
/// - Zero recursive `Box` pointers (even dropping a 50,000-node `CompiledExpr` is `O(1)` stack space).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledExpr<L> {
	code: Vec<Instr>,
	literals: Vec<L>,
}

impl<L> CompiledExpr<L> {
	/// Number of bytecode instructions in this compiled program.
	#[inline]
	#[must_use]
	pub fn instruction_count(&self) -> usize {
		self.code.len()
	}

	/// Slice of leaf literals referenced by this compiled program.
	#[inline]
	#[must_use]
	pub fn literals(&self) -> &[L] {
		&self.literals
	}

	/// Transforms every leaf literal `L` into `M` while keeping the compiled jump-threaded bytecode intact!
	#[must_use]
	pub fn map_literals<M, F>(self, map_fn: F) -> CompiledExpr<M>
	where
		F: FnMut(L) -> M,
	{
		CompiledExpr {
			code: self.code,
			literals: self.literals.into_iter().map(map_fn).collect(),
		}
	}

	/// Fallibly transforms every leaf literal `L` into `M` while keeping the compiled jump-threaded bytecode intact!
	///
	/// # Errors
	///
	/// Propagates the first `Err(E)` returned by `try_map_fn`.
	pub fn try_map_literals<M, E, F>(self, mut try_map_fn: F) -> Result<CompiledExpr<M>, E>
	where
		F: FnMut(L) -> Result<M, E>,
	{
		let mut mapped = Vec::with_capacity(self.literals.len());
		for lit in self.literals {
			mapped.push(try_map_fn(lit)?);
		}
		Ok(CompiledExpr {
			code: self.code,
			literals: mapped,
		})
	}

	/// Compiles an [`Expr<L>`] AST into a flat jump-threaded [`CompiledExpr<L>`] using an explicit heap work-stack.
	#[allow(clippy::missing_panics_doc)]
	#[must_use]
	pub fn from_expr(expr: Expr<L>) -> Self {
		enum Work<T> {
			Emit(Expr<T>),
			EmitInvert,
			PatchAnd(usize),
			PatchOr(usize),
			EmitPushXor,
			EmitXorPop,
		}

		let mut code = Vec::new();
		let mut literals = Vec::new();
		let mut stack = alloc::vec![Work::Emit(expr)];

		while let Some(item) = stack.pop() {
			match item {
				Work::Emit(node) => match node {
					Expr::Const(b) => code.push(Instr::LoadConst(b)),
					Expr::Literal(lit) => {
						let id = u32::try_from(literals.len()).expect("literal count exceeds u32::MAX");
						literals.push(lit);
						code.push(Instr::EvalLiteral(id));
					}
					Expr::Not(inner) => {
						stack.push(Work::EmitInvert);
						stack.push(Work::Emit(*inner));
					}
					Expr::And(lhs, rhs) => {
						// Execution order: Emit(lhs) -> PatchAnd_placeholder? Wait: we don't know placeholder index until AFTER lhs is emitted!
						// Use a mid-marker `BeginAndRhs(rhs)`!
						stack.push(Work::Emit(*rhs));
						stack.push(Work::PatchAnd(usize::MAX)); // sentinel meaning "emit AndShortCircuit here, then patch after rhs!"
						stack.push(Work::Emit(*lhs));
					}
					Expr::Or(lhs, rhs) => {
						stack.push(Work::Emit(*rhs));
						stack.push(Work::PatchOr(usize::MAX));
						stack.push(Work::Emit(*lhs));
					}
					Expr::Xor(lhs, rhs) => {
						stack.push(Work::EmitXorPop);
						stack.push(Work::Emit(*rhs));
						stack.push(Work::EmitPushXor);
						stack.push(Work::Emit(*lhs));
					}
				},
				Work::EmitInvert => code.push(Instr::Invert),
				Work::EmitPushXor => code.push(Instr::PushXorLhs),
				Work::EmitXorPop => code.push(Instr::XorPop),
				Work::PatchAnd(usize::MAX) => {
					// `lhs` just finished; `Work::Emit(rhs)` is currently on top of `stack`!
					let rhs_work = stack.pop().expect("rhs work present");
					let jump_idx = code.len();
					code.push(Instr::AndShortCircuit { skip_pc: 0 });
					stack.push(Work::PatchAnd(jump_idx));
					stack.push(rhs_work);
				}
				Work::PatchAnd(jump_idx) => {
					code.push(Instr::AndJoinMask);
					let after_pc = u32::try_from(code.len()).expect("bytecode length exceeds u32::MAX");
					code[jump_idx] = Instr::AndShortCircuit { skip_pc: after_pc };
				}
				Work::PatchOr(usize::MAX) => {
					let rhs_work = stack.pop().expect("rhs work present");
					let jump_idx = code.len();
					code.push(Instr::OrShortCircuit { skip_pc: 0 });
					stack.push(Work::PatchOr(jump_idx));
					stack.push(rhs_work);
				}
				Work::PatchOr(jump_idx) => {
					code.push(Instr::OrJoinMask);
					let after_pc = u32::try_from(code.len()).expect("bytecode length exceeds u32::MAX");
					code[jump_idx] = Instr::OrShortCircuit { skip_pc: after_pc };
				}
			}
		}

		Self { code, literals }
	}

	/// Non-recursive, `O(1)`-jumping short-circuit fallible evaluation.
	///
	/// # Errors
	///
	/// Propagates the first `Err(E)` returned by `eval_literal`.
	pub fn eval<F, E>(&self, mut eval_literal: F) -> Result<bool, E>
	where
		F: FnMut(&L) -> Result<bool, E>,
	{
		let mut acc = false;
		let mut xor_stack: Vec<bool> = Vec::new();
		let mut pc = 0_usize;

		while pc < self.code.len() {
			match self.code[pc] {
				Instr::LoadConst(b) => {
					acc = b;
					pc += 1;
				}
				Instr::EvalLiteral(id) => {
					acc = eval_literal(&self.literals[id as usize])?;
					pc += 1;
				}
				Instr::Invert => {
					acc = !acc;
					pc += 1;
				}
				Instr::AndShortCircuit { skip_pc } => {
					if acc {
						pc += 1;
					} else {
						pc = skip_pc as usize;
					}
				}
				Instr::OrShortCircuit { skip_pc } => {
					if acc {
						pc = skip_pc as usize;
					} else {
						pc += 1;
					}
				}
				Instr::AndJoinMask | Instr::OrJoinMask => {
					pc += 1;
				}
				Instr::PushXorLhs => {
					xor_stack.push(acc);
					pc += 1;
				}
				Instr::XorPop => {
					let lhs = xor_stack.pop().unwrap_or(false);
					acc ^= lhs;
					pc += 1;
				}
			}
		}

		Ok(acc)
	}

	/// Non-recursive, `O(1)`-jumping short-circuit infallible evaluation.
	#[must_use]
	pub fn eval_infallible<F>(&self, mut eval_literal: F) -> bool
	where
		F: FnMut(&L) -> bool,
	{
		let mut acc = false;
		let mut xor_stack: Vec<bool> = Vec::new();
		let mut pc = 0_usize;

		while pc < self.code.len() {
			match self.code[pc] {
				Instr::LoadConst(b) => {
					acc = b;
					pc += 1;
				}
				Instr::EvalLiteral(id) => {
					acc = eval_literal(&self.literals[id as usize]);
					pc += 1;
				}
				Instr::Invert => {
					acc = !acc;
					pc += 1;
				}
				Instr::AndShortCircuit { skip_pc } => {
					if acc {
						pc += 1;
					} else {
						pc = skip_pc as usize;
					}
				}
				Instr::OrShortCircuit { skip_pc } => {
					if acc {
						pc = skip_pc as usize;
					} else {
						pc += 1;
					}
				}
				Instr::AndJoinMask | Instr::OrJoinMask => {
					pc += 1;
				}
				Instr::PushXorLhs => {
					xor_stack.push(acc);
					pc += 1;
				}
				Instr::XorPop => {
					let lhs = xor_stack.pop().unwrap_or(false);
					acc ^= lhs;
					pc += 1;
				}
			}
		}

		acc
	}

	/// Non-recursive 64-row bit-parallel VM evaluation (`bit i` = row `i`, evaluating 64 rows per instruction!).
	///
	/// Short-circuits entire RHS subtrees in `O(1)` whenever all 64 lanes become `0` (`And`) or `u64::MAX` (`Or`).
	#[must_use]
	pub fn eval_mask_u64<F>(&self, mut eval_literal_mask: F) -> u64
	where
		F: FnMut(&L) -> u64,
	{
		let mut acc = 0_u64;
		let mut mask_stack: Vec<u64> = Vec::new();
		let mut pc = 0_usize;

		while pc < self.code.len() {
			match self.code[pc] {
				Instr::LoadConst(b) => {
					acc = if b { u64::MAX } else { 0 };
					pc += 1;
				}
				Instr::EvalLiteral(id) => {
					acc = eval_literal_mask(&self.literals[id as usize]);
					pc += 1;
				}
				Instr::Invert => {
					acc = !acc;
					pc += 1;
				}
				Instr::AndShortCircuit { skip_pc } => {
					if acc == 0 {
						pc = skip_pc as usize;
					} else {
						mask_stack.push(acc);
						pc += 1;
					}
				}
				Instr::AndJoinMask => {
					let lhs = mask_stack.pop().unwrap_or(u64::MAX);
					acc &= lhs;
					pc += 1;
				}
				Instr::OrShortCircuit { skip_pc } => {
					if acc == u64::MAX {
						pc = skip_pc as usize;
					} else {
						mask_stack.push(acc);
						pc += 1;
					}
				}
				Instr::OrJoinMask => {
					let lhs = mask_stack.pop().unwrap_or(0);
					acc |= lhs;
					pc += 1;
				}
				Instr::PushXorLhs => {
					mask_stack.push(acc);
					pc += 1;
				}
				Instr::XorPop => {
					let lhs = mask_stack.pop().unwrap_or(0);
					acc ^= lhs;
					pc += 1;
				}
			}
		}

		acc
	}
}

/// Zero-recursion, zero-`Box` arena compiler directly from zero-copy `SpannedToken<'a>` into [`CompiledExpr<Cow<'a, str>>`].
///
/// Builds an internal flat `u32`-indexed node arena via Shunting-Yard and emits jump-threaded bytecode iteratively,
/// guaranteeing `O(1)` call-stack usage even at 50,000+ levels of parenthesis or unary `NOT` nesting!
#[allow(clippy::too_many_lines)]
pub(crate) fn compile_tokens_to_vm<'a>(tokens: Vec<SpannedToken<'a>>, input_len: usize) -> Result<CompiledExpr<Cow<'a, str>>, SyntaxError> {
	enum ArenaNode {
		Literal(u32),
		Not(u32),
		And(u32, u32),
		Xor(u32, u32),
		Or(u32, u32),
	}

	enum EmitWork {
		Node(u32),
		Invert,
		BeginAndRhs(u32),
		FinishAnd(usize),
		BeginOrRhs(u32),
		FinishOr(usize),
		PushXor,
		XorPop,
	}

	if tokens.is_empty() {
		return Ok(CompiledExpr {
			code: alloc::vec![Instr::EvalLiteral(0)],
			literals: alloc::vec![Cow::Borrowed("")],
		});
	}

	let mut arena: Vec<ArenaNode> = Vec::with_capacity(tokens.len());
	let mut literals: Vec<Cow<'a, str>> = Vec::new();
	let mut ops: Vec<(OpKind, Span)> = Vec::new();
	let mut values: Vec<u32> = Vec::new();
	let mut expecting_operand = true;
	let mut last_span = Span::new(0, 0);

	let apply_arena_op = |op: OpKind, span: Span, vals: &mut Vec<u32>, nodes: &mut Vec<ArenaNode>| -> Result<(), SyntaxError> {
		match op {
			OpKind::Not => {
				let inner = vals.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
				let id = u32::try_from(nodes.len()).expect("arena exceeds u32::MAX");
				nodes.push(ArenaNode::Not(inner));
				vals.push(id);
				Ok(())
			}
			OpKind::And | OpKind::Xor | OpKind::Or => {
				let rhs = vals.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
				let lhs = vals.pop().ok_or(SyntaxError::new(SyntaxErrorKind::MissingOperand, span))?;
				let id = u32::try_from(nodes.len()).expect("arena exceeds u32::MAX");
				let node = match op {
					OpKind::And => ArenaNode::And(lhs, rhs),
					OpKind::Xor => ArenaNode::Xor(lhs, rhs),
					OpKind::Or => ArenaNode::Or(lhs, rhs),
					_ => unreachable!(),
				};
				nodes.push(node);
				vals.push(id);
				Ok(())
			}
			OpKind::OpenParen | OpKind::CloseParen => Err(SyntaxError::new(SyntaxErrorKind::UnmatchedOpenParen, span)),
		}
	};

	for tok in tokens {
		last_span = tok.span;
		match tok.kind {
			RawToken::Literal(cow) => {
				if !expecting_operand {
					return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, tok.span));
				}
				let lit_id = u32::try_from(literals.len()).expect("literals exceed u32::MAX");
				literals.push(cow);
				let node_id = u32::try_from(arena.len()).expect("arena exceeds u32::MAX");
				arena.push(ArenaNode::Literal(lit_id));
				values.push(node_id);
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
					apply_arena_op(top_op, op_span, &mut values, &mut arena)?;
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
				let prec = arena_precedence(bin_op);
				while let Some(&(top_op, op_span)) = ops.last() {
					if top_op == OpKind::OpenParen || arena_precedence(top_op) < prec {
						break;
					}
					let _ = ops.pop();
					apply_arena_op(top_op, op_span, &mut values, &mut arena)?;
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
		apply_arena_op(top_op, op_span, &mut values, &mut arena)?;
	}

	if values.len() != 1 {
		return Err(SyntaxError::new(SyntaxErrorKind::UnexpectedOperand, last_span));
	}

	let root_id = values[0];

	// Iteratively emit jump-threaded bytecode from the flat arena:
	let mut code = Vec::with_capacity(arena.len() * 2);
	let mut work = alloc::vec![EmitWork::Node(root_id)];

	while let Some(step) = work.pop() {
		match step {
			EmitWork::Node(id) => match arena[id as usize] {
				ArenaNode::Literal(lit_id) => code.push(Instr::EvalLiteral(lit_id)),
				ArenaNode::Not(inner) => {
					work.push(EmitWork::Invert);
					work.push(EmitWork::Node(inner));
				}
				ArenaNode::And(lhs, rhs) => {
					work.push(EmitWork::BeginAndRhs(rhs));
					work.push(EmitWork::Node(lhs));
				}
				ArenaNode::Or(lhs, rhs) => {
					work.push(EmitWork::BeginOrRhs(rhs));
					work.push(EmitWork::Node(lhs));
				}
				ArenaNode::Xor(lhs, rhs) => {
					work.push(EmitWork::XorPop);
					work.push(EmitWork::Node(rhs));
					work.push(EmitWork::PushXor);
					work.push(EmitWork::Node(lhs));
				}
			},
			EmitWork::Invert => code.push(Instr::Invert),
			EmitWork::BeginAndRhs(rhs) => {
				let jump_idx = code.len();
				code.push(Instr::AndShortCircuit { skip_pc: 0 });
				work.push(EmitWork::FinishAnd(jump_idx));
				work.push(EmitWork::Node(rhs));
			}
			EmitWork::FinishAnd(jump_idx) => {
				code.push(Instr::AndJoinMask);
				let after_pc = u32::try_from(code.len()).expect("bytecode exceeds u32::MAX");
				code[jump_idx] = Instr::AndShortCircuit { skip_pc: after_pc };
			}
			EmitWork::BeginOrRhs(rhs) => {
				let jump_idx = code.len();
				code.push(Instr::OrShortCircuit { skip_pc: 0 });
				work.push(EmitWork::FinishOr(jump_idx));
				work.push(EmitWork::Node(rhs));
			}
			EmitWork::FinishOr(jump_idx) => {
				code.push(Instr::OrJoinMask);
				let after_pc = u32::try_from(code.len()).expect("bytecode exceeds u32::MAX");
				code[jump_idx] = Instr::OrShortCircuit { skip_pc: after_pc };
			}
			EmitWork::PushXor => code.push(Instr::PushXorLhs),
			EmitWork::XorPop => code.push(Instr::XorPop),
		}
	}

	Ok(CompiledExpr { code, literals })
}

const fn arena_precedence(op: OpKind) -> u8 {
	match op {
		OpKind::Not => 40,
		OpKind::And => 30,
		OpKind::Xor => 20,
		OpKind::Or => 10,
		OpKind::OpenParen | OpKind::CloseParen => 0,
	}
}
