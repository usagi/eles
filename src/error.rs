//! Byte-span-annotated syntax errors with visual caret (`^`) diagnostics, plus generic [`ElesError`].

use alloc::string::String;
use core::{
	convert::Infallible,
	fmt::{self, Display},
};

/// Half-open byte range `[start, end)` inside the source query string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
	/// Inclusive start byte offset in the input string.
	pub start: usize,
	/// Exclusive end byte offset in the input string.
	pub end: usize,
}

impl Span {
	/// Constructs a new byte [`Span`].
	#[inline]
	#[must_use]
	pub const fn new(start: usize, end: usize) -> Self {
		Self { start, end }
	}

	/// Byte length of the span (`end.saturating_sub(start)`).
	#[inline]
	#[must_use]
	pub const fn len(self) -> usize {
		self.end.saturating_sub(self.start)
	}

	/// Returns `true` if `start >= end`.
	#[inline]
	#[must_use]
	pub const fn is_empty(self) -> bool {
		self.start >= self.end
	}
}

/// Specific category of structural syntax error encountered while scanning or parsing a query.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SyntaxErrorKind {
	/// An [`crate::ElesOption`] token or separator is empty or ambiguous.
	InvalidOption(&'static str),
	/// A double-quoted literal (`"..."`) reached end-of-input without a closing `"`.
	UnterminatedQuote,
	/// An opening parenthesis was never closed before the end of the expression.
	UnmatchedOpenParen,
	/// A closing parenthesis appeared without a matching opening parenthesis.
	UnmatchedCloseParen,
	/// An operator or empty parenthesized group lacked a required operand.
	MissingOperand,
	/// Two operands or parenthesized sub-expressions appeared consecutively without a binary operator
	/// (when `ElesOption::implicit_and` is `false`).
	UnexpectedOperand,
}

impl Display for SyntaxErrorKind {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::InvalidOption(msg) => write!(f, "invalid ElesOption configuration: {msg}"),
			Self::UnterminatedQuote => f.write_str("unterminated double-quoted literal"),
			Self::UnmatchedOpenParen => f.write_str("unmatched opening parenthesis"),
			Self::UnmatchedCloseParen => f.write_str("unmatched closing parenthesis"),
			Self::MissingOperand => f.write_str("missing operand for logical operator or group"),
			Self::UnexpectedOperand => f.write_str("unexpected adjacent operand without a binary operator"),
		}
	}
}

/// Span-annotated structural syntax error returned when compiling a malformed query.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SyntaxError {
	/// Category of syntax failure.
	pub kind: SyntaxErrorKind,
	/// Byte range in the input query pointing to the offending token (or end-of-input).
	pub span: Span,
}

impl SyntaxError {
	/// Creates a [`SyntaxError`] from a [`SyntaxErrorKind`] and byte [`Span`].
	#[inline]
	#[must_use]
	pub const fn new(kind: SyntaxErrorKind, span: Span) -> Self {
		Self { kind, span }
	}

	/// Renders a human-friendly 2-line caret (`^`) diagnostic against the original `source` query string.
	///
	/// ```rust
	/// use eles::compile;
	///
	/// let query = "tag:rust && (( stars>100 || active";
	/// let err = compile(query).unwrap_err();
	/// let diag = err.format_diagnostic(query);
	/// assert!(diag.contains("^^ unmatched opening parenthesis"));
	/// ```
	#[must_use]
	pub fn format_diagnostic(&self, source: &str) -> String {
		let clamped_start = clamp_char_boundary(source, self.span.start.min(source.len()));
		let clamped_end = clamp_char_boundary(source, self.span.end.min(source.len()).max(clamped_start));

		// Replace control characters like tabs/newlines with single spaces for stable 1-line caret alignment.
		let single_line: String = source
			.chars()
			.map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
			.collect();
		let col = source[..clamped_start].chars().count();
		let caret_width = source[clamped_start..clamped_end].chars().count().max(1);

		let spaces = " ".repeat(col);
		let carets = "^".repeat(caret_width);
		alloc::format!("{single_line}\n{spaces}{carets} {}", self.kind)
	}
}

fn clamp_char_boundary(s: &str, mut idx: usize) -> usize {
	while idx > 0 && !s.is_char_boundary(idx) {
		idx -= 1;
	}
	idx
}

impl Display for SyntaxError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{} (at bytes {}..{})", self.kind, self.span.start, self.span.end)
	}
}

impl core::error::Error for SyntaxError {}

/// Combined error returned by [`crate::solve`] and [`crate::solve_with`], generic over the caller's literal error `E`.
///
/// `Display` formats [`ElesError::Literal`] directly via `E`'s `Display` implementation so domain error messages
/// pass through cleanly without wrapper noise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElesError<E = Infallible> {
	/// Logical expression structure (`&&`, `||`, `^^`, `!!`, parentheses, quotes) was malformed.
	Syntax(SyntaxError),
	/// Caller's literal evaluation closure returned `Err(E)`.
	Literal(E),
}

impl<E: Display> Display for ElesError<E> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Syntax(err) => Display::fmt(err, f),
			Self::Literal(err) => Display::fmt(err, f),
		}
	}
}

impl<E> core::error::Error for ElesError<E>
where
	E: core::error::Error + 'static,
{
	fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
		match self {
			Self::Syntax(err) => Some(err),
			Self::Literal(err) => Some(err),
		}
	}
}

impl<E> From<SyntaxError> for ElesError<E> {
	fn from(err: SyntaxError) -> Self {
		Self::Syntax(err)
	}
}
