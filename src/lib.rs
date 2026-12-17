//! [![github]](https://github.com/usagi/eles)&ensp;[![crates-io]](https://crates.io/crates/eles)&ensp;[![docs-rs]](https://docs.rs/eles)&ensp;[![ci]](https://github.com/usagi/eles/actions/workflows/ci.yml)
//!
//! [github]: https://img.shields.io/badge/github-8da0cb?style=for-the-badge&labelColor=555555&logo=github
//! [crates-io]: https://img.shields.io/badge/crates.io-fc8d62?style=for-the-badge&labelColor=555555&logo=rust
//! [docs-rs]: https://img.shields.io/badge/docs.rs-66c2a5?style=for-the-badge&labelColor=555555&logo=docs.rs
//! [ci]: https://img.shields.io/github/actions/workflow/status/usagi/eles/ci.yml?style=for-the-badge&labelColor=555555&logo=githubactions&label=CI
//!
//! # `eles` — Extensible Logical Expression Solver
//!
//! Zero-dependency, `#![no_std]` (`alloc`), `#![forbid(unsafe_code)]` boolean query compiler, algebraic optimizer,
//! and jump-threaded flat Bytecode / 64-row bit-parallel VM that layers full Boolean algebra and search-engine query
//! syntax onto **any** domain predicate ("Bring-Your-Own-Atom").
//!
//! ## Quick Start
//!
//! ### 1. Add a GitHub / Google-Style Search Bar in 3 Lines
//!
//! ```rust
//! use eles::{ElesOption, compile_vm_with};
//!
//! let vm = compile_vm_with(r#"rust (wasm OR nostd) -legacy "zero copy""#, ElesOption::search_query()).unwrap();
//! let doc = "A zero copy nostd parser written in rust";
//! assert!(vm.eval_infallible(|term| doc.contains(term.as_ref())));
//! ```
//!
//! ### 2. Algebraic Simplification, Cost-Ordered Predicate Pushdown & 64-Row Bit-Parallel Evaluation
//!
//! ```rust
//! use eles::compile;
//!
//! // Parse -> algebraically simplify -> push cheap checks before expensive checks -> compile to flat VM:
//! let vm = compile("(( regex:/slow.*/ && id>100 )) || (( flag && !! flag ))")
//!     .unwrap()
//!     .simplify()
//!     .optimize_by_cost(|lit| if lit.starts_with("regex:") { 100 } else { 1 })
//!     .into_vm();
//!
//! // Evaluate 64 rows simultaneously in a single u64 bitwise pass:
//! let batch_mask: u64 = vm.eval_mask_u64(|lit| match lit.as_str() {
//!     "id>100" => 0b1010,
//!     "regex:/slow.*/" => 0b1100,
//!     _ => 0,
//! });
//! assert_eq!(batch_mask, 0b1000);
//! ```

#![no_std]

extern crate alloc;

mod ast;
mod eles_option;
mod error;
mod tokenize;
mod vm;

use alloc::{borrow::Cow, string::String};
use core::borrow::Borrow;

pub use crate::{
	ast::{Dnf, Expr, SignedLiteral},
	eles_option::{
		DEFAULT_AND_OPERATOR, DEFAULT_CLOSE_PARENTHESIS, DEFAULT_NOT_OPERATOR, DEFAULT_OPEN_PARENTHESIS, DEFAULT_OR_OPERATOR,
		DEFAULT_SEPARATOR, DEFAULT_XOR_OPERATOR, ElesOption,
	},
	error::{ElesError, Span, SyntaxError, SyntaxErrorKind},
	vm::CompiledExpr,
};

/// Compiles `input` using [`ElesOption::default`] into an algebraic [`Expr<String>`] AST
/// (supporting [`Expr::simplify`], [`Expr::partial_eval`], [`Expr::optimize_by_cost`], [`Expr::to_nnf`],
/// [`Expr::to_dnf`], and [`Expr::into_vm`]).
///
/// # Errors
///
/// Returns [`SyntaxError`] (with byte [`Span`] and [`SyntaxError::format_diagnostic`]) if the query is malformed.
pub fn compile(input: &str) -> Result<Expr<String>, SyntaxError> {
	compile_with(input, ElesOption::default())
}

/// Compiles `input` using a custom [`ElesOption`] (by value or `&ElesOption`) into an algebraic [`Expr<String>`] AST.
///
/// # Errors
///
/// Returns [`SyntaxError`] if `eles_option` is invalid or if the query is malformed.
pub fn compile_with<O: Borrow<ElesOption>>(input: &str, eles_option: O) -> Result<Expr<String>, SyntaxError> {
	let tokens = tokenize::tokenize(input, eles_option.borrow())?;
	ast::parse_tokens_to_expr(tokens, input.len())
}

/// Zero-copy, zero-recursion compilation of `input` directly into a flat jump-threaded [`CompiledExpr<Cow<'a, str>>`] VM
/// using [`ElesOption::default`].
///
/// Borrows `&'a str` slices directly from `input` without heap-allocating per-literal `String`s and handles
/// arbitrary nesting depth (`50,000+` levels) without call-stack recursion.
///
/// # Errors
///
/// Returns [`SyntaxError`] if the query is malformed.
pub fn compile_vm(input: &str) -> Result<CompiledExpr<Cow<'_, str>>, SyntaxError> {
	compile_vm_with(input, ElesOption::default())
}

/// Zero-copy, zero-recursion compilation of `input` directly into a flat jump-threaded [`CompiledExpr<Cow<'a, str>>`] VM
/// using a custom [`ElesOption`].
///
/// # Errors
///
/// Returns [`SyntaxError`] if `eles_option` is invalid or if the query is malformed.
pub fn compile_vm_with<O: Borrow<ElesOption>>(input: &str, eles_option: O) -> Result<CompiledExpr<Cow<'_, str>>, SyntaxError> {
	let tokens = tokenize::tokenize(input, eles_option.borrow())?;
	vm::compile_tokens_to_vm(tokens, input.len())
}

/// Compiles and evaluates `input` in one shot using the zero-copy flat Bytecode VM with [`ElesOption::default`]
/// and a fallible `literal_to_bool` closure (short-circuiting `&&` and `||`).
///
/// # Errors
///
/// Returns [`ElesError::Syntax`] if the boolean expression structure is invalid, or [`ElesError::Literal`]
/// if `literal_to_bool` returns an error on a reached leaf literal.
pub fn solve<F, E>(input: &str, literal_to_bool: F) -> Result<bool, ElesError<E>>
where
	F: FnMut(&str) -> Result<bool, E>,
{
	solve_with(input, literal_to_bool, ElesOption::default())
}

/// Compiles and evaluates `input` in one shot using the zero-copy flat Bytecode VM with a custom [`ElesOption`]
/// and a fallible `literal_to_bool` closure (short-circuiting `&&` and `||`).
///
/// # Errors
///
/// Returns [`ElesError::Syntax`] if `eles_option` or the query syntax is invalid, or [`ElesError::Literal`]
/// if `literal_to_bool` returns an error on a reached leaf literal.
pub fn solve_with<F, E, O>(input: &str, mut literal_to_bool: F, eles_option: O) -> Result<bool, ElesError<E>>
where
	F: FnMut(&str) -> Result<bool, E>,
	O: Borrow<ElesOption>,
{
	let vm = compile_vm_with(input, eles_option)?;
	vm.eval(|lit| literal_to_bool(lit.as_ref())).map_err(ElesError::Literal)
}

/// Compiles and evaluates `input` in one shot using the zero-copy flat Bytecode VM with [`ElesOption::default`]
/// and an infallible `literal_to_bool` predicate (short-circuiting `&&` and `||`).
///
/// # Errors
///
/// Returns [`SyntaxError`] if the query syntax is malformed.
pub fn solve_infallible<F>(input: &str, mut literal_to_bool: F) -> Result<bool, SyntaxError>
where
	F: FnMut(&str) -> bool,
{
	let vm = compile_vm(input)?;
	Ok(vm.eval_infallible(|lit| literal_to_bool(lit.as_ref())))
}

/// Compiles and evaluates `input` in one shot using the zero-copy flat Bytecode VM with a custom [`ElesOption`]
/// and an infallible `literal_to_bool` predicate (short-circuiting `&&` and `||`).
///
/// # Errors
///
/// Returns [`SyntaxError`] if `eles_option` or the query syntax is malformed.
pub fn solve_infallible_with<F, O>(input: &str, mut literal_to_bool: F, eles_option: O) -> Result<bool, SyntaxError>
where
	F: FnMut(&str) -> bool,
	O: Borrow<ElesOption>,
{
	let vm = compile_vm_with(input, eles_option)?;
	Ok(vm.eval_infallible(|lit| literal_to_bool(lit.as_ref())))
}
