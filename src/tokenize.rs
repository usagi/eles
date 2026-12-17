//! Zero-copy `&'a str` (`Cow<'a, str>`) span-tracking lexical scanner supporting:
//! - Custom multi-char or single-char operators and parentheses
//! - Attached parentheses (`((a && b))`, `(a AND b)`) that preserve inner function calls (`is_exists(abc)`)
//! - Double-quoted phrase & key-value protection (`"foo && bar"`, `author:"Usagi Ito"`)
//! - Search-engine prefix negation (`-legacy`, `-(a OR b)`) and implicit `AND` (`rust wasm`)

use alloc::{borrow::Cow, string::String, vec::Vec};

use crate::{ElesOption, Span, SyntaxError, SyntaxErrorKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpKind {
	And,
	Or,
	Xor,
	Not,
	OpenParen,
	CloseParen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RawToken<'a> {
	Op(OpKind),
	Literal(Cow<'a, str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpannedToken<'a> {
	pub kind: RawToken<'a>,
	pub span: Span,
}

pub(crate) fn validate_option(o: &ElesOption) -> Result<(), SyntaxError> {
	if o.separator.is_empty() {
		return Err(SyntaxError::new(
			SyntaxErrorKind::InvalidOption("`separator` must not be empty"),
			Span::new(0, 0),
		));
	}
	let tokens = [
		o.open_parenthesis.as_str(),
		o.close_parenthesis.as_str(),
		o.and_operator.as_str(),
		o.or_operator.as_str(),
		o.xor_operator.as_str(),
		o.not_operator.as_str(),
	];
	if tokens.iter().any(|t| t.trim().is_empty()) {
		return Err(SyntaxError::new(
			SyntaxErrorKind::InvalidOption("operator and parenthesis tokens must not be empty"),
			Span::new(0, 0),
		));
	}
	if o.open_parenthesis == o.close_parenthesis {
		return Err(SyntaxError::new(
			SyntaxErrorKind::InvalidOption("`open_parenthesis` and `close_parenthesis` must be distinct"),
			Span::new(0, 0),
		));
	}
	Ok(())
}

#[derive(Clone)]
struct PendingWord<'a> {
	text: Cow<'a, str>,
	span: Span,
	was_quoted: bool,
}

/// Scans `input` into a sequence of span-annotated tokens, borrowing `&'a str` slices directly from `input`
/// whenever literals require no unescaping or separator re-joining.
#[allow(clippy::too_many_lines)]
pub(crate) fn tokenize<'a>(input: &'a str, o: &ElesOption) -> Result<Vec<SpannedToken<'a>>, SyntaxError> {
	validate_option(o)?;

	let raw_segments = scan_raw_segments(input, o)?;
	let mut out: Vec<SpannedToken<'a>> = Vec::with_capacity(raw_segments.len());
	let mut literal_run: Vec<(Cow<'a, str>, Span)> = Vec::new();

	let flush_literal_run = |run: &mut Vec<(Cow<'a, str>, Span)>, dest: &mut Vec<SpannedToken<'a>>| {
		if run.is_empty() {
			return;
		}
		if run.len() == 1 {
			let (text, span) = run.pop().unwrap();
			dest.push(SpannedToken {
				kind: RawToken::Literal(text),
				span,
			});
			return;
		}
		let start = run.first().unwrap().1.start;
		let end = run.last().unwrap().1.end;
		// Check if all pieces are contiguous in `input` separated only by single `o.separator` instances — if so, zero-copy slice!
		if matches!(input.get(start..end), Some(slice) if can_borrow_directly(slice, run, &o.separator)) {
			run.clear();
			dest.push(SpannedToken {
				kind: RawToken::Literal(Cow::Borrowed(&input[start..end])),
				span: Span::new(start, end),
			});
			return;
		}
		let mut joined = String::new();
		for (idx, (piece, _)) in run.iter().enumerate() {
			if idx > 0 {
				joined.push_str(&o.separator);
			}
			joined.push_str(piece);
		}
		run.clear();
		dest.push(SpannedToken {
			kind: RawToken::Literal(Cow::Owned(joined)),
			span: Span::new(start, end),
		});
	};

	for seg in raw_segments {
		match seg {
			Segment::Op(op, span) => {
				flush_literal_run(&mut literal_run, &mut out);
				out.push(SpannedToken {
					kind: RawToken::Op(op),
					span,
				});
			}
			Segment::Word(word) => {
				if !word.was_quoted
					&& let Some(op) = match_operator_word(&word.text, o)
				{
					flush_literal_run(&mut literal_run, &mut out);
					out.push(SpannedToken {
						kind: RawToken::Op(op),
						span: word.span,
					});
					continue;
				}

				if o.implicit_and {
					// In search-query (`implicit_and`) mode, each whitespace-separated word or quoted phrase is its own atomic literal!
					flush_literal_run(&mut literal_run, &mut out);
					out.push(SpannedToken {
						kind: RawToken::Literal(word.text),
						span: word.span,
					});
				} else {
					literal_run.push((word.text, word.span));
				}
			}
		}
	}

	flush_literal_run(&mut literal_run, &mut out);

	if o.implicit_and { Ok(insert_implicit_ands(out)) } else { Ok(out) }
}

fn can_borrow_directly(slice: &str, run: &[(Cow<'_, str>, Span)], sep: &str) -> bool {
	let expected_len: usize = run.iter().map(|(s, _)| s.len()).sum::<usize>() + sep.len() * run.len().saturating_sub(1);
	if slice.len() != expected_len {
		return false;
	}
	let mut offset = 0;
	for (idx, (piece, _)) in run.iter().enumerate() {
		if idx > 0 {
			if !slice[offset..].starts_with(sep) {
				return false;
			}
			offset += sep.len();
		}
		if !slice[offset..].starts_with(piece.as_ref()) {
			return false;
		}
		offset += piece.len();
	}
	true
}

fn match_operator_word(word: &str, o: &ElesOption) -> Option<OpKind> {
	let eq = |a: &str, b: &str| {
		if o.case_insensitive_operators {
			a.eq_ignore_ascii_case(b)
		} else {
			a == b
		}
	};

	if word == o.open_parenthesis {
		Some(OpKind::OpenParen)
	} else if word == o.close_parenthesis {
		Some(OpKind::CloseParen)
	} else if eq(word, &o.and_operator) {
		Some(OpKind::And)
	} else if eq(word, &o.or_operator) {
		Some(OpKind::Or)
	} else if eq(word, &o.xor_operator) {
		Some(OpKind::Xor)
	} else if eq(word, &o.not_operator) {
		Some(OpKind::Not)
	} else {
		None
	}
}

/// Inserts `OpKind::And` wherever an expression-ending token (`Literal` or `CloseParen`) is followed directly
/// by an expression-starting token (`Literal`, `OpenParen`, or `Not`).
fn insert_implicit_ands<'a>(tokens: Vec<SpannedToken<'a>>) -> Vec<SpannedToken<'a>> {
	let mut out: Vec<SpannedToken<'a>> = Vec::with_capacity(tokens.len() * 2);
	for tok in tokens {
		if let Some(prev) = out.last() {
			let prev_ends_term = matches!(prev.kind, RawToken::Literal(_) | RawToken::Op(OpKind::CloseParen));
			let next_starts_term = matches!(tok.kind, RawToken::Literal(_) | RawToken::Op(OpKind::OpenParen | OpKind::Not));
			if prev_ends_term && next_starts_term {
				out.push(SpannedToken {
					kind: RawToken::Op(OpKind::And),
					span: Span::new(prev.span.end, tok.span.start),
				});
			}
		}
		out.push(tok);
	}
	out
}

enum Segment<'a> {
	Op(OpKind, Span),
	Word(PendingWord<'a>),
}

/// Low-level character/byte scanner splitting on `o.separator`, handling `"..."` quotes, attached leading
/// `open_parenthesis` / prefix-negation characters, and excess trailing `close_parenthesis`.
#[allow(clippy::too_many_lines)]
fn scan_raw_segments<'a>(input: &'a str, o: &ElesOption) -> Result<Vec<Segment<'a>>, SyntaxError> {
	let sep = o.separator.as_str();
	let open_p = o.open_parenthesis.as_str();
	let close_p = o.close_parenthesis.as_str();
	let mut segments = Vec::new();
	let mut pos = 0_usize;
	let mut unclosed_inner_parens = 0_usize;

	while pos < input.len() {
		// 1. Skip leading separators and ASCII whitespace around separators
		if input[pos..].starts_with(sep) {
			pos += sep.len();
			continue;
		}
		if sep == " "
			&& let Some(ch) = input[pos..].chars().next()
			&& ch.is_whitespace()
		{
			pos += ch.len_utf8();
			continue;
		}

		// 2. Leading `open_parenthesis`:
		// - If followed immediately by separator or EOI -> exact `open_parenthesis` token
		// - Or if `allow_attached_parens` is enabled -> peel leading `open_parenthesis` immediately!
		if input[pos..].starts_with(open_p) {
			let after = pos + open_p.len();
			if o.allow_attached_parens || after == input.len() || is_at_separator(input, after, sep) {
				unclosed_inner_parens = 0;
				segments.push(Segment::Op(OpKind::OpenParen, Span::new(pos, after)));
				pos = after;
				continue;
			}
		}

		// 3. Leading `close_parenthesis` when standalone or attached right before another close/separator:
		if input[pos..].starts_with(close_p) {
			let after = pos + close_p.len();
			if o.allow_attached_parens || after == input.len() || is_at_separator(input, after, sep) {
				unclosed_inner_parens = 0;
				segments.push(Segment::Op(OpKind::CloseParen, Span::new(pos, after)));
				pos = after;
				continue;
			}
		}

		// 4. Single-char prefix negation (e.g. `-legacy`, `-"phrase"`, `-(a OR b)` in `search_query` mode)
		if !o.prefix_negation_chars.is_empty()
			&& let Some(ch) = input[pos..].chars().next()
			&& o.prefix_negation_chars.contains(ch)
		{
			let after = pos + ch.len_utf8();
			// Only treat as prefix negation if immediately attached to an operand/quote/paren (not standalone `- `)
			if after < input.len() && !is_at_separator(input, after, sep) {
				// Make sure we don't steal the start of a multi-char operator like `!!` if `!` is in `prefix_negation_chars`
				if !input[pos..].starts_with(o.not_operator.as_str()) {
					segments.push(Segment::Op(OpKind::Not, Span::new(pos, after)));
					pos = after;
					continue;
				}
			}
		}

		// 5. Standalone double-quoted phrase at token start (`"foo && bar"`)
		if o.allow_quoted_literals && input.as_bytes()[pos] == b'"' {
			let (unescaped, next_pos) = scan_quoted_string(input, pos)?;
			// After closing `"`, peel any attached trailing `close_parenthesis` if `allow_attached_parens` is active!
			segments.push(Segment::Word(PendingWord {
				text: unescaped,
				span: Span::new(pos, next_pos),
				was_quoted: true,
			}));
			pos = next_pos;
			continue;
		}

		// 6. Scan a word token until `sep` (respecting embedded `"..."` quotes like `author:"Usagi Ito"`!)
		let word_start = pos;
		let mut has_quotes = false;
		let mut built = String::new();
		let mut plain_cursor = pos;

		while pos < input.len() && !is_at_separator(input, pos, sep) {
			if o.allow_quoted_literals && input.as_bytes()[pos] == b'"' {
				if !has_quotes {
					has_quotes = true;
					built.push_str(&input[plain_cursor..pos]);
				}
				let (inner, next_pos) = scan_quoted_string(input, pos)?;
				built.push_str(&inner);
				pos = next_pos;
				plain_cursor = pos;
				continue;
			}
			let ch = input[pos..].chars().next().unwrap();
			if has_quotes {
				built.push(ch);
			}
			pos += ch.len_utf8();
		}

		let word_end = pos;
		if has_quotes {
			// Word contained an embedded quoted value (e.g. `tag:"web gpu"`), check if unquoted tail had attached `close_parenthesis`:
			let unquoted_tail_len = word_end - plain_cursor;
			let mut trailing_closes: Vec<Span> = Vec::new();
			let mut cur_end = word_end;
			let mut stripped_bytes = 0_usize;

			if o.allow_attached_parens {
				while unquoted_tail_len >= stripped_bytes + close_p.len() && built.ends_with(close_p) {
					let new_len = built.len() - close_p.len();
					built.truncate(new_len);
					let close_start = cur_end - close_p.len();
					trailing_closes.push(Span::new(close_start, cur_end));
					cur_end = close_start;
					stripped_bytes += close_p.len();
				}
			}

			segments.push(Segment::Word(PendingWord {
				text: Cow::Owned(built),
				span: Span::new(word_start, cur_end),
				was_quoted: true,
			}));
			for span in trailing_closes.into_iter().rev() {
				segments.push(Segment::Op(OpKind::CloseParen, span));
			}
		} else {
			// Pure zero-copy `&'a str` slice! Check for excess trailing `close_parenthesis` (e.g. `false))` or `is_exists(abc))`).
			let mut raw_slice = &input[word_start..word_end];
			let mut trailing_closes: Vec<Span> = Vec::new();
			let mut cur_end = word_end;

			if o.allow_attached_parens {
				let (opens, mut closes) = count_delims_right_aligned(raw_slice, open_p, close_p);
				let floor = opens.saturating_add(unclosed_inner_parens);
				while raw_slice.len() > close_p.len() && closes > floor && raw_slice.ends_with(close_p) {
					let close_start = cur_end - close_p.len();
					trailing_closes.push(Span::new(close_start, cur_end));
					cur_end = close_start;
					raw_slice = &input[word_start..cur_end];
					closes -= 1;
				}
				unclosed_inner_parens = unclosed_inner_parens.saturating_add(opens).saturating_sub(closes);
			}

			segments.push(Segment::Word(PendingWord {
				text: Cow::Borrowed(raw_slice),
				span: Span::new(word_start, cur_end),
				was_quoted: false,
			}));
			for span in trailing_closes.into_iter().rev() {
				segments.push(Segment::Op(OpKind::CloseParen, span));
			}
		}
	}

	Ok(segments)
}

fn is_at_separator(input: &str, pos: usize, sep: &str) -> bool {
	if input[pos..].starts_with(sep) {
		return true;
	}
	sep == " " && input[pos..].chars().next().is_some_and(char::is_whitespace)
}

/// Counts `(opens, closes)` in `O(len)` time, matching `close_p` greedily from the right end so
/// `"fn(x)))"` with `close_p = "))"` counts the trailing `"))"` accurately and runs in strictly linear time
/// even on 20,000+ consecutive attached closing parentheses.
fn count_delims_right_aligned(word: &str, open_p: &str, close_p: &str) -> (usize, usize) {
	if open_p == "(" && close_p == ")" {
		(bytecount_ascii(word, b'('), bytecount_ascii(word, b')'))
	} else {
		let opens = word.matches(open_p).count();
		let mut closes = 0_usize;
		let mut slice = word;
		while let Some(idx) = slice.rfind(close_p) {
			closes += 1;
			slice = &slice[..idx];
		}
		(opens, closes)
	}
}

#[allow(clippy::naive_bytecount)]
fn bytecount_ascii(s: &str, needle: u8) -> usize {
	s.as_bytes().iter().filter(|&&b| b == needle).count()
}

/// Scans `"..."` starting at byte `quote_start` (where `input.as_bytes()[quote_start] == b'"'`),
/// borrowing `&'a str` directly when no `\` escapes appear inside the quotes!
fn scan_quoted_string(input: &str, quote_start: usize) -> Result<(Cow<'_, str>, usize), SyntaxError> {
	let inner_start = quote_start + 1;
	let bytes = input.as_bytes();
	let mut i = inner_start;
	let mut has_escapes = false;

	while i < bytes.len() {
		match bytes[i] {
			b'\\' => {
				has_escapes = true;
				i += 1;
				if i >= bytes.len() {
					return Err(SyntaxError::new(
						SyntaxErrorKind::UnterminatedQuote,
						Span::new(quote_start, input.len()),
					));
				}
				let ch_len = input[i..].chars().next().map_or(1, char::len_utf8);
				i += ch_len;
			}
			b'"' => {
				let content_end = i;
				let after_quote = i + 1;
				if !has_escapes {
					return Ok((Cow::Borrowed(&input[inner_start..content_end]), after_quote));
				}
				let mut unescaped = String::with_capacity(content_end - inner_start);
				let mut chars = input[inner_start..content_end].chars();
				while let Some(c) = chars.next() {
					if c == '\\' {
						if let Some(esc) = chars.next() {
							match esc {
								'n' => unescaped.push('\n'),
								'r' => unescaped.push('\r'),
								't' => unescaped.push('\t'),
								other => unescaped.push(other),
							}
						}
					} else {
						unescaped.push(c);
					}
				}
				return Ok((Cow::Owned(unescaped), after_quote));
			}
			_ => {
				let ch_len = input[i..].chars().next().map_or(1, char::len_utf8);
				i += ch_len;
			}
		}
	}

	Err(SyntaxError::new(
		SyntaxErrorKind::UnterminatedQuote,
		Span::new(quote_start, input.len()),
	))
}
