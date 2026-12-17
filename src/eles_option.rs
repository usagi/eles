//! Configurable operator, parenthesis, quoting, and search-engine query syntax for `eles`.

use alloc::{borrow::ToOwned, string::String};

/// Default opening grouping token (`"(("`, chosen so single `(` inside domain literals like `is_exists(x)` is preserved).
pub const DEFAULT_OPEN_PARENTHESIS: &str = "((";
/// Default closing grouping token (`"))"`).
pub const DEFAULT_CLOSE_PARENTHESIS: &str = "))";
/// Default logical AND token (`"&&"`).
pub const DEFAULT_AND_OPERATOR: &str = "&&";
/// Default logical OR token (`"||"`).
pub const DEFAULT_OR_OPERATOR: &str = "||";
/// Default logical XOR token (`"^^"`).
pub const DEFAULT_XOR_OPERATOR: &str = "^^";
/// Default unary logical NOT token (`"!!"`).
pub const DEFAULT_NOT_OPERATOR: &str = "!!";
/// Default token separator (`" "`).
pub const DEFAULT_SEPARATOR: &str = " ";

/// Syntax and lexical configuration specifying parenthesis, operator, separator, quoting, and search-bar rules.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ElesOption {
	/// Grouping open token (default: `"(("`).
	pub open_parenthesis: String,
	/// Grouping close token (default: `"))"`).
	pub close_parenthesis: String,
	/// Logical conjunction (`AND`) token (default: `"&&"`).
	pub and_operator: String,
	/// Logical disjunction (`OR`) token (default: `"||"`).
	pub or_operator: String,
	/// Logical exclusive-OR (`XOR`) token (default: `"^^"`).
	pub xor_operator: String,
	/// Unary prefix negation (`NOT`) token (default: `"!!"`).
	pub not_operator: String,
	/// Token separator used to split operators and parentheses from literals (default: `" "`).
	pub separator: String,
	/// Recognize `open_parenthesis` at token start and excess `close_parenthesis` at token end even without
	/// surrounding spaces (e.g. `((a && b))` or `(is_exists(x) AND y)`). Default: `true`.
	pub allow_attached_parens: bool,
	/// Recognize `"..."` double-quoted substrings (with `\"` and `\\` escapes) so operators and spaces inside
	/// quotes stay part of a single literal (e.g. `"foo && bar"` or `author:"Usagi Ito"`). Default: `true`.
	pub allow_quoted_literals: bool,
	/// Match `and_operator`, `or_operator`, `xor_operator`, and `not_operator` ASCII case-insensitively. Default: `false`.
	pub case_insensitive_operators: bool,
	/// Insert an implicit `AND` between adjacent literals, parenthesized groups, or prefix-negated terms
	/// (search-engine query style: `rust wasm (cli OR gui)` -> `rust AND wasm AND (cli OR gui)`). Default: `false`.
	pub implicit_and: bool,
	/// Characters recognized as attached single-character prefix negation at the start of a token or group
	/// (for example `"-!"` in [`Self::search_query`], turning `-legacy` or `-(a OR b)` into `NOT`). Default: `""`.
	pub prefix_negation_chars: String,
}

impl Default for ElesOption {
	fn default() -> Self {
		Self {
			open_parenthesis: DEFAULT_OPEN_PARENTHESIS.to_owned(),
			close_parenthesis: DEFAULT_CLOSE_PARENTHESIS.to_owned(),
			and_operator: DEFAULT_AND_OPERATOR.to_owned(),
			or_operator: DEFAULT_OR_OPERATOR.to_owned(),
			xor_operator: DEFAULT_XOR_OPERATOR.to_owned(),
			not_operator: DEFAULT_NOT_OPERATOR.to_owned(),
			separator: DEFAULT_SEPARATOR.to_owned(),
			allow_attached_parens: true,
			allow_quoted_literals: true,
			case_insensitive_operators: false,
			implicit_and: false,
			prefix_negation_chars: String::new(),
		}
	}
}

impl ElesOption {
	/// Creates a custom syntax configuration with explicit parenthesis, operator, and separator strings.
	///
	/// Attached parentheses and double-quoted literals are enabled by default; use [`Self::with_attached_parens`]
	/// or [`Self::with_quoted_literals`] to customize.
	#[must_use]
	pub fn new(
		open_parenthesis: &str,
		close_parenthesis: &str,
		and_operator: &str,
		or_operator: &str,
		xor_operator: &str,
		not_operator: &str,
		separator: &str,
	) -> Self {
		Self {
			open_parenthesis: open_parenthesis.to_owned(),
			close_parenthesis: close_parenthesis.to_owned(),
			and_operator: and_operator.to_owned(),
			or_operator: or_operator.to_owned(),
			xor_operator: xor_operator.to_owned(),
			not_operator: not_operator.to_owned(),
			separator: separator.to_owned(),
			..Self::default()
		}
	}

	/// GitHub / Google / log-viewer search-bar preset:
	/// - Single parentheses `(` and `)` (attached or spaced, preserving function calls like `has(x)`)
	/// - Case-insensitive `AND`, `OR`, `XOR`, `NOT` keywords
	/// - **Implicit `AND`** between space-separated terms (`rust async` -> `rust AND async`)
	/// - **Prefix `-` and `!` negation** (`-deprecated`, `!experimental`, `-(a OR b)`)
	/// - **Double-quoted exact phrases** (`"zero copy"`, `tag:"web gpu"`)
	#[must_use]
	pub fn search_query() -> Self {
		Self {
			open_parenthesis: String::from("("),
			close_parenthesis: String::from(")"),
			and_operator: String::from("AND"),
			or_operator: String::from("OR"),
			xor_operator: String::from("XOR"),
			not_operator: String::from("NOT"),
			separator: String::from(" "),
			allow_attached_parens: true,
			allow_quoted_literals: true,
			case_insensitive_operators: true,
			implicit_and: true,
			prefix_negation_chars: String::from("-!"),
		}
	}

	/// Explicit SQL / filter keyword preset (`"("`, `")"`, case-insensitive `"AND"`, `"OR"`, `"XOR"`, `"NOT"`, `" "`),
	/// where multi-word unquoted literals between operators are joined into a single literal.
	#[must_use]
	pub fn keyword_style() -> Self {
		Self {
			case_insensitive_operators: true,
			..Self::new("(", ")", "AND", "OR", "XOR", "NOT", " ")
		}
	}

	/// Single-parenthesis C-like symbol preset (`"("`, `")"`, `"&&"`, `"||"`, `"^"`, `"!"`, `" "`).
	#[must_use]
	pub fn c_style_single_parens() -> Self {
		Self::new("(", ")", "&&", "||", "^", "!", " ")
	}

	/// Overrides opening and closing parenthesis tokens.
	#[must_use]
	pub fn with_parens(mut self, open: &str, close: &str) -> Self {
		open.clone_into(&mut self.open_parenthesis);
		close.clone_into(&mut self.close_parenthesis);
		self
	}

	/// Overrides `AND`, `OR`, `XOR`, and `NOT` operator tokens.
	#[must_use]
	pub fn with_operators(mut self, and_op: &str, or_op: &str, xor_op: &str, not_op: &str) -> Self {
		and_op.clone_into(&mut self.and_operator);
		or_op.clone_into(&mut self.or_operator);
		xor_op.clone_into(&mut self.xor_operator);
		not_op.clone_into(&mut self.not_operator);
		self
	}

	/// Overrides the token separator string.
	#[must_use]
	pub fn with_separator(mut self, separator: &str) -> Self {
		separator.clone_into(&mut self.separator);
		self
	}

	/// Enables or disables attached parenthesis splitting (e.g. `((a && b))` without spaces).
	#[must_use]
	pub const fn with_attached_parens(mut self, enabled: bool) -> Self {
		self.allow_attached_parens = enabled;
		self
	}

	/// Enables or disables `"..."` quoted literal protection.
	#[must_use]
	pub const fn with_quoted_literals(mut self, enabled: bool) -> Self {
		self.allow_quoted_literals = enabled;
		self
	}

	/// Enables or disables ASCII case-insensitive operator matching.
	#[must_use]
	pub const fn with_case_insensitive_operators(mut self, enabled: bool) -> Self {
		self.case_insensitive_operators = enabled;
		self
	}

	/// Enables or disables implicit `AND` insertion between adjacent terms.
	#[must_use]
	pub const fn with_implicit_and(mut self, enabled: bool) -> Self {
		self.implicit_and = enabled;
		self
	}

	/// Sets single-character prefix negation symbols (such as `"-!"`).
	#[must_use]
	pub fn with_prefix_negation_chars(mut self, chars: &str) -> Self {
		chars.clone_into(&mut self.prefix_negation_chars);
		self
	}
}
