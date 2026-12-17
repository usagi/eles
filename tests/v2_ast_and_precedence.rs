use std::borrow::Cow;

use eles::{
	CompiledExpr, ElesError, ElesOption, Expr, SyntaxErrorKind, compile, compile_vm, compile_vm_with, compile_with, solve,
	solve_infallible, solve_infallible_with, solve_with,
};

type Oracle4 = fn(bool, bool, bool, bool) -> bool;

#[allow(clippy::too_many_lines, clippy::nonminimal_bool, clippy::overly_complex_bool_expr)]
#[test]
fn exhaustive_truth_table_equivalence_across_all_7_engines_and_64_lane_bitmask() {
	// Formulas over 4 variables {a, b, c, d} exercising precedence, deep De Morgan negations, XOR chains,
	// idempotence, complements, absorption, and attached parentheses `((...))`:
	let formulas: &[(&str, Oracle4)] = &[
		("a || b && c", |a, b, c, _| a || (b && c)),
		("a && b || c && d", |a, b, c, d| (a && b) || (c && d)),
		("a ^^ b && c || !! d", |a, b, c, d| (a ^ (b && c)) || !d),
		("!! (( a && !! b )) ^^ (( !! c || d ))", |a, b, c, d| !(a && !b) ^ (!c || d)),
		("!! !! !! (( a ^^ b ^^ c ^^ d ))", |a, b, c, d| !(a ^ b ^ c ^ d)),
		("((a || b)) && ((a || !! b)) && ((c || c))", |a, b, c, _| (a || b) && (a || !b) && c),
		("((a && !! a)) || ((b && ((b || c))))", |_, b, _, _| b),
		("((a || !! a)) && ((d ^^ d))", |_, _, _, _| false),
		("((a ^^ !! a)) && ((b || !! c))", |_, b, c, _| b || !c),
		("((((a && b)) || ((!! a && c)))) ^^ ((d && ((b || !! c))))", |a, b, c, d| {
			((a && b) || (!a && c)) ^ (d && (b || !c))
		}),
	];

	// Build a 64-lane batch covering all 16 truth assignments of (a, b, c, d) repeated 4x in shuffled order:
	let mut mask_a = 0_u64;
	let mut mask_b = 0_u64;
	let mut mask_c = 0_u64;
	let mut mask_d = 0_u64;
	let mut lane_vars = [(false, false, false, false); 64];

	for (lane, slot) in lane_vars.iter_mut().enumerate() {
		let perm = (lane.wrapping_mul(7).wrapping_add(3)) & 0xF;
		let a = (perm & 1) != 0;
		let b = (perm & 2) != 0;
		let c = (perm & 4) != 0;
		let d = (perm & 8) != 0;
		*slot = (a, b, c, d);
		if a {
			mask_a |= 1_u64 << lane;
		}
		if b {
			mask_b |= 1_u64 << lane;
		}
		if c {
			mask_c |= 1_u64 << lane;
		}
		if d {
			mask_d |= 1_u64 << lane;
		}
	}

	for &(formula, oracle) in formulas {
		let ast = compile(formula).unwrap_or_else(|e| panic!("compile failed for `{formula}`: {e}"));
		let simplified = ast.clone().simplify();
		let cost_opt = ast.clone().optimize_by_cost(|lit| match lit.as_str() {
			"d" => 1,
			"c" => 5,
			"b" => 20,
			_ => 100,
		});
		let nnf = ast.to_nnf();
		let dnf = ast.to_dnf();
		let vm_from_ast = simplified.clone().into_vm();
		let vm_direct = compile_vm(formula).unwrap();

		// 1. Check all 16 scalar truth assignments across every representation:
		for bits in 0_u8..16 {
			let a = (bits & 1) != 0;
			let b = (bits & 2) != 0;
			let c = (bits & 4) != 0;
			let d = (bits & 8) != 0;
			let expected = oracle(a, b, c, d);

			let lookup = |s: &str| match s {
				"a" => a,
				"b" => b,
				"c" => c,
				"d" => d,
				other => panic!("unexpected literal `{other}`"),
			};

			assert_eq!(
				solve_infallible(formula, lookup).unwrap(),
				expected,
				"direct solve `{formula}` bits={bits}"
			);
			assert_eq!(ast.eval_infallible(|s| lookup(s)), expected, "raw AST `{formula}` bits={bits}");
			assert_eq!(
				simplified.eval_infallible(|s| lookup(s)),
				expected,
				"simplified AST `{formula}` bits={bits}"
			);
			assert_eq!(
				cost_opt.eval_infallible(|s| lookup(s)),
				expected,
				"cost_opt AST `{formula}` bits={bits}"
			);
			assert_eq!(nnf.eval_infallible(|s| lookup(s)), expected, "NNF `{formula}` bits={bits}");
			assert_eq!(dnf.eval_infallible(|s| lookup(s)), expected, "DNF `{formula}` bits={bits}");
			assert_eq!(
				vm_from_ast.eval_infallible(|s| lookup(s)),
				expected,
				"VM(from_ast) `{formula}` bits={bits}"
			);
			assert_eq!(
				vm_direct.eval_infallible(|s| lookup(s.as_ref())),
				expected,
				"VM(direct) `{formula}` bits={bits}"
			);
		}

		// 2. Check 64-lane bit-parallel `eval_mask_u64` on both AST and Bytecode VM (plus all-0 and all-1 short-circuits!):
		let mask_lookup = |s: &str| match s {
			"a" => mask_a,
			"b" => mask_b,
			"c" => mask_c,
			"d" => mask_d,
			other => panic!("unexpected literal `{other}`"),
		};

		let ast_mask = ast.eval_mask_u64(|s| mask_lookup(s));
		let vm_ast_mask = vm_from_ast.eval_mask_u64(|s| mask_lookup(s));
		let vm_direct_mask = vm_direct.eval_mask_u64(|s| mask_lookup(s.as_ref()));
		assert_eq!(ast_mask, vm_ast_mask, "AST vs VM(from_ast) u64 mask mismatch on `{formula}`");
		assert_eq!(ast_mask, vm_direct_mask, "AST vs VM(direct) u64 mask mismatch on `{formula}`");

		for (lane, &(a, b, c, d)) in lane_vars.iter().enumerate() {
			let actual_bit = ((vm_direct_mask >> lane) & 1) != 0;
			assert_eq!(actual_bit, oracle(a, b, c, d), "lane {lane} mismatch on `{formula}`");
		}
	}
}

#[test]
fn search_query_mode_handles_implicit_and_quotes_prefix_negation_cjk_and_negative_numbers() {
	let opt = ElesOption::search_query();

	// Implicit AND + case-insensitive OR + `-` negation + `!` negation + quoted phrase containing operators & escapes:
	let query = r#"rust (wasm or nostd) -legacy !deprecated "zero && copy" author:"Usagi \"U.N.\" Ito" temp>-10 札幌 -(閉店 OR 休業)"#;
	let vm = compile_vm_with(query, &opt).unwrap();

	// Verify zero-copy borrowing for plain unescaped tokens:
	assert!(vm.literals().iter().any(|c| matches!(c, Cow::Borrowed("rust"))));
	assert!(vm.literals().iter().any(|c| matches!(c, Cow::Borrowed("zero && copy"))));
	assert!(vm.literals().iter().any(|c| matches!(c, Cow::Borrowed("temp>-10"))));
	assert!(vm.literals().iter().any(|c| c.as_ref() == r#"author:Usagi "U.N." Ito"#));

	let good_doc: &[&str] = &["rust", "nostd", "zero && copy", r#"author:Usagi "U.N." Ito"#, "temp>-10", "札幌"];
	assert!(vm.eval_infallible(|term| good_doc.contains(&term.as_ref())));

	// Adding `"閉店"` triggers `-(閉店 OR 休業)` -> false!
	let closed_doc: &[&str] = &[
		"rust",
		"nostd",
		"zero && copy",
		r#"author:Usagi "U.N." Ito"#,
		"temp>-10",
		"札幌",
		"閉店",
	];
	assert!(!vm.eval_infallible(|term| closed_doc.contains(&term.as_ref())));

	// Attached single-parens with multi-word function call inside `keyword_style()`:
	let kw = ElesOption::keyword_style();
	assert!(
		solve_infallible_with(
			"(do(your, already, parser) AND check(x)) OR fallback",
			|lit| matches!(lit, "do(your, already, parser)" | "check(x)"),
			kw,
		)
		.unwrap()
	);
}

#[test]
fn deep_20000_level_nesting_compiles_evaluates_and_drops_without_stack_overflow() {
	let depth = 20_000_usize;

	// 1. 20,000 nested parentheses `(( (( ... true ... )) ))`
	let mut deep_parens = String::with_capacity(depth * 6 + 8);
	for _ in 0..depth {
		deep_parens.push_str("((");
	}
	deep_parens.push_str("true");
	for _ in 0..depth {
		deep_parens.push_str("))");
	}
	let vm_parens = compile_vm(&deep_parens).expect("compile 20,000 nested parens");
	assert!(vm_parens.eval_infallible(|s| s == "true"));
	drop(vm_parens);

	// 2. 20,000 chained unary negations `!! !! ... true` (even count -> true)
	let mut deep_nots = String::with_capacity(depth * 3 + 8);
	for _ in 0..depth {
		deep_nots.push_str("!! ");
	}
	deep_nots.push_str("true");
	let vm_nots = compile_vm(&deep_nots).expect("compile 20,000 chained NOTs");
	assert!(vm_nots.eval_infallible(|s| s == "true"));
}

#[test]
fn algebraic_simplification_partial_eval_cost_pushdown_and_dnf_bounds() {
	// 1. Algebraic simplification collapses tautologies, contradictions, and absorptions:
	assert_eq!(compile("a && !! a").unwrap().simplify(), Expr::Const(false));
	assert_eq!(compile("a || !! a").unwrap().simplify(), Expr::Const(true));
	assert_eq!(compile("a ^^ a").unwrap().simplify(), Expr::Const(false));
	assert_eq!(compile("a ^^ !! a").unwrap().simplify(), Expr::Const(true));
	assert_eq!(
		compile("!! !! (( a && (( a || b )) ))").unwrap().simplify(),
		Expr::Literal(String::from("a"))
	);

	// 2. Partial evaluation folds static platform constants and prunes dead subtrees:
	let pruned = compile("(( os:windows && gpu:dx12 )) || (( os:linux && gpu:vulkan ))")
		.unwrap()
		.partial_eval(|lit| match lit.as_str() {
			"os:windows" => Some(true),
			"os:linux" => Some(false),
			_ => None,
		});
	assert_eq!(pruned, Expr::Literal(String::from("gpu:dx12")));

	// 3. Cost-based predicate pushdown reorders cheap checks before expensive checks so expensive checks short-circuit!
	let optimized = compile("regex_slow_1000 && db_io_500 && int_fast_1")
		.unwrap()
		.optimize_by_cost(|lit| match lit.as_str() {
			"int_fast_1" => 1,
			"db_io_500" => 500,
			_ => 1_000,
		})
		.into_vm();

	let mut visited = Vec::new();
	let result = optimized.eval_infallible(|lit| {
		visited.push(lit.clone());
		// `int_fast_1` fails immediately -> neither `db_io_500` nor `regex_slow_1000` is ever called!
		lit != "int_fast_1"
	});
	assert!(!result);
	assert_eq!(visited, vec!["int_fast_1"]);

	// 4. 64-lane `eval_mask_u64` also short-circuits RHS when all 64 lanes of LHS are 0 (`And`) or u64::MAX (`Or`):
	let mut mask_visited = Vec::new();
	let mask_out = optimized.eval_mask_u64(|lit| {
		mask_visited.push(lit.clone());
		0_u64 // all 64 rows fail `int_fast_1`
	});
	assert_eq!(mask_out, 0);
	assert_eq!(mask_visited, vec!["int_fast_1"]);

	// 5. DNF contradiction pruning & `try_to_dnf` max-clause cap:
	let unsat_dnf = compile("a && !! a").unwrap().to_dnf();
	assert!(unsat_dnf.is_unsatisfiable());
	let taut_dnf = compile("a || !! a").unwrap().to_dnf();
	assert!(taut_dnf.is_tautology());

	// 6-variable XOR expands to 2^5 = 32 DNF minterms; capping `max_clauses` at 8 returns `None` safely:
	let xor6 = compile("x1 ^^ x2 ^^ x3 ^^ x4 ^^ x5 ^^ x6").unwrap();
	assert!(xor6.try_to_dnf(8).is_none());
	assert_eq!(xor6.try_to_dnf(64).unwrap().clauses.len(), 32);

	// 6. `CompiledExpr::try_map_literals` pre-compiles domain filters directly on bytecode:
	let typed_vm: CompiledExpr<u32> = compile_vm("10 && (( 20 || 30 ))")
		.unwrap()
		.try_map_literals(|cow| cow.parse::<u32>())
		.unwrap();
	assert_eq!(typed_vm.instruction_count(), 7);
	assert!(typed_vm.eval_infallible(|&n| n <= 20));
}

#[test]
fn procedural_200_random_formula_fuzz_equivalence_and_fallible_short_circuit_matrix() {
	struct XorShift64(u64);
	impl XorShift64 {
		fn next(&mut self) -> u64 {
			let mut x = self.0;
			x ^= x << 13;
			x ^= x >> 7;
			x ^= x << 17;
			self.0 = x;
			x
		}
	}

	fn gen_formula(rng: &mut XorShift64, depth: u32) -> String {
		if depth == 0 || (rng.next() % 10) < 3 {
			let vars = ["v0", "v1", "v2", "v3"];
			let idx = usize::try_from(rng.next() & 3).unwrap();
			let v = vars[idx];
			if (rng.next() & 1) == 0 {
				String::from(v)
			} else {
				format!("!! {v}")
			}
		} else {
			match rng.next() % 5 {
				0 => format!("!! (( {} ))", gen_formula(rng, depth - 1)),
				1 => format!("(({} && {}))", gen_formula(rng, depth - 1), gen_formula(rng, depth - 1)),
				2 => format!("(({} || {}))", gen_formula(rng, depth - 1), gen_formula(rng, depth - 1)),
				3 => format!("(({} ^^ {}))", gen_formula(rng, depth - 1), gen_formula(rng, depth - 1)),
				_ => format!(
					"{} || {} && {}",
					gen_formula(rng, depth - 1),
					gen_formula(rng, depth - 1),
					gen_formula(rng, depth - 1)
				),
			}
		}
	}

	let mut rng = XorShift64(0xE1E5_2026_CAFE_BEEF);
	let masks = [
		0xAAAA_AAAA_AAAA_AAAA_u64,
		0xCCCC_CCCC_CCCC_CCCC_u64,
		0xF0F0_F0F0_F0F0_F0F0_u64,
		0xFF00_FF00_FF00_FF00_u64,
	];

	for i in 0..200 {
		let formula = gen_formula(&mut rng, 4);
		let ast = compile(&formula).unwrap_or_else(|e| panic!("fuzz #{i} compile failed on `{formula}`: {e}"));
		let simp = ast.clone().simplify();
		let cost_opt = ast.clone().optimize_by_cost(|s| u64::from(s.as_bytes()[1]));
		let nnf = ast.to_nnf();
		let vm_direct = compile_vm(&formula).unwrap();
		let vm_simp = simp.clone().into_vm();

		let expected_mask = ast.eval_mask_u64(|s| masks[(s.as_bytes()[1] - b'0') as usize]);
		assert_eq!(
			vm_direct.eval_mask_u64(|s| masks[(s.as_bytes()[1] - b'0') as usize]),
			expected_mask,
			"fuzz #{i} vm_direct mask"
		);
		assert_eq!(
			vm_simp.eval_mask_u64(|s| masks[(s.as_bytes()[1] - b'0') as usize]),
			expected_mask,
			"fuzz #{i} vm_simp mask"
		);
		assert_eq!(
			cost_opt.eval_mask_u64(|s| masks[(s.as_bytes()[1] - b'0') as usize]),
			expected_mask,
			"fuzz #{i} cost_opt mask"
		);
		assert_eq!(
			nnf.eval_mask_u64(|s| masks[(s.as_bytes()[1] - b'0') as usize]),
			expected_mask,
			"fuzz #{i} nnf mask"
		);

		for lane in 0..16 {
			let bit_expected = ((expected_mask >> lane) & 1) != 0;
			let scalar = vm_direct.eval_infallible(|s| {
				let idx = (s.as_bytes()[1] - b'0') as usize;
				((masks[idx] >> lane) & 1) != 0
			});
			assert_eq!(scalar, bit_expected, "fuzz #{i} lane {lane} on `{formula}`");
		}
	}

	// Fallible short-circuit matrix (`Ok` skips `Err`, non-short-circuiting branch propagates `Err`) + quoted operator literal:
	let eval_fallible = |q: &str| {
		solve_with(
			q,
			|lit| match lit {
				"T" | "AND" => Ok(true), // literal word "AND" protected by quotes!
				"F" => Ok(false),
				other => Err(format!("err:{other}")),
			},
			ElesOption::search_query(),
		)
	};
	assert_eq!(eval_fallible("F AND BOOM"), Ok(false));
	assert_eq!(eval_fallible("T OR BOOM"), Ok(true));
	assert_eq!(eval_fallible("T AND BOOM"), Err(ElesError::Literal(String::from("err:BOOM"))));
	assert_eq!(eval_fallible("F OR BOOM"), Err(ElesError::Literal(String::from("err:BOOM"))));
	assert_eq!(eval_fallible(r#""AND" AND T"#), Ok(true));
}

#[test]
fn span_diagnostics_and_multibyte_utf8_caret_alignment() {
	let q_unclosed = "日本語タグ && (( stars>100 || active";
	let err = compile(q_unclosed).unwrap_err();
	assert_eq!(err.kind, SyntaxErrorKind::UnmatchedOpenParen);
	assert_eq!(&q_unclosed[err.span.start..err.span.end], "((");
	let diag = err.format_diagnostic(q_unclosed);
	assert_eq!(
		diag,
		"日本語タグ && (( stars>100 || active\n         ^^ unmatched opening parenthesis"
	);

	let q_quote = r#"tag:rust && "unterminated phrase"#;
	let err_q = compile(q_quote).unwrap_err();
	assert_eq!(err_q.kind, SyntaxErrorKind::UnterminatedQuote);
	assert!(err_q.format_diagnostic(q_quote).contains("unterminated double-quoted literal"));

	assert_eq!(compile("true || false ))").unwrap_err().kind, SyntaxErrorKind::UnmatchedCloseParen);
	assert_eq!(compile("true &&").unwrap_err().kind, SyntaxErrorKind::MissingOperand);
	assert_eq!(compile("(( ))").unwrap_err().kind, SyntaxErrorKind::MissingOperand);
	assert_eq!(
		compile("(( true )) (( false ))").unwrap_err().kind,
		SyntaxErrorKind::UnexpectedOperand
	);

	let syntax_err: Result<bool, ElesError<&'static str>> = solve("(( true", |_| Ok(true));
	assert!(matches!(
		syntax_err,
		Err(ElesError::Syntax(se)) if se.kind == SyntaxErrorKind::UnmatchedOpenParen
	));
	assert!(compile_with("true", ElesOption::default().with_parens("(", "(")).is_err());
}
