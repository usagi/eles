[![github]](https://github.com/usagi/eles)&ensp;[![crates-io]](https://crates.io/crates/eles)&ensp;[![docs-rs]](https://docs.rs/eles)&ensp;[![ci]](https://github.com/usagi/eles/actions/workflows/ci.yml)

[github]: https://img.shields.io/badge/github-8da0cb?style=for-the-badge&labelColor=555555&logo=github
[crates-io]: https://img.shields.io/badge/crates.io-fc8d62?style=for-the-badge&labelColor=555555&logo=rust
[docs-rs]: https://img.shields.io/badge/docs.rs-66c2a5?style=for-the-badge&labelColor=555555&logo=docs.rs
[ci]: https://img.shields.io/github/actions/workflow/status/usagi/eles/ci.yml?style=for-the-badge&labelColor=555555&logo=githubactions&label=CI

**English** | [日本語 (README.ja.md)](https://github.com/usagi/eles/blob/main/README.ja.md)

# `eles` — Extensible Logical Expression Solver

**Zero-dependency, `#![no_std]` (`alloc`) boolean query compiler, algebraic optimizer, and jump-threaded 64-row bit-parallel VM that adds full Boolean algebra and search-bar syntax onto *any* domain predicate.**

Most parser libraries force a false choice:
- **Parser combinators (`nom`, `winnow`, `chumsky`, `pest`)** make you build a full lexer, precedence climber, quote unescaper, and AST evaluator from scratch just to let users combine filter terms with `AND` / `OR` / `NOT` and parentheses.
- **Expression evaluators (`evalexpr`, scripting engines)** lock you into their own fixed value types and expression grammar.

**`eles` takes the "Bring-Your-Own-Atom" approach**: you supply a 3-line closure that evaluates **one atomic condition** in your domain (a tag filter, log substring, regex, ECS component check, RBAC rule, SQL/index predicate, or Japanese keyword), and `eles` gives you a complete **query compiler + algebraic optimizer + non-recursive bytecode & 64-row bitmask VM**.

---

## 3-Line Search Bar Demo

Add a full GitHub / Google / log-viewer search bar — with **implicit `AND`**, case-insensitive `AND`/`OR`/`XOR`/`NOT`, `-` / `!` prefix negation, `( ... )` grouping, and `"..."` exact phrases — in **3 lines of Rust**:

```rust
use eles::{ElesOption, compile_vm_with};

let vm = compile_vm_with(r#"rust (wasm OR nostd) -legacy "zero copy""#, ElesOption::search_query()).unwrap();
let matches = vm.eval_infallible(|term| my_document.contains(term.as_ref()));
```

---

## Why `eles` (`v2.0`) Stands Out

| Capability | `eles` (`v2.0`) | General Parsers (`winnow` / `pest`) | Fixed Evaluators (`evalexpr`) |
| --- | :---: | :---: | :---: |
| Bring any opaque domain syntax (`tag:x`, `fn(a, b)`, CJK, emoji) | **Built-in (`1` closure)** | Write grammar from scratch | Fixed grammar only |
| External dependencies / `#![no_std]` (`alloc`) / `#![forbid(unsafe_code)]` | **`0` deps · `no_std` · safe** | Varies | `std` + heavy deps |
| Zero-copy `&'a str` lexing & non-recursive jump-threaded Bytecode VM | **Yes (`20,000+` nesting safe)** | Manual | Tree walk |
| 64-row bit-parallel SIMD-friendly evaluation (`eval_mask_u64`) | **Yes (`64` rows / instruction)** | Manual | No |
| Algebraic simplification, partial evaluation & **cost-based predicate pushdown** | **Yes (`simplify`, `optimize_by_cost`)** | Manual | No |
| Negation Normal Form (`to_nnf`) & Disjunctive Normal Form (`to_dnf`) for SQL / indexes | **Yes** | Manual | No |
| Google/GitHub search-bar mode (`implicit AND`, `-negation`, `"quotes"`) | **1-line preset** | Manual | No |
| Byte `Span` & visual caret (`^`) syntax diagnostics | **Built-in** | Extra crates (`ariadne` / `miette`) | Basic |

---

## Architecture Pipeline

```text
Query (&'a str)
  │
  ├─► [Fast Path] Zero-Copy Cow<'a, str> Scanner ──► Non-Recursive Arena ──► Flat Jump-Threaded Bytecode VM (CompiledExpr)
  │                                                                             ├── .eval(...) / .eval_infallible(...)   [O(1) branch-skipping jumps]
  │                                                                             └── .eval_mask_u64(...)                  [64 rows per CPU instruction!]
  │
  └─► [Planner Path] compile() ──► Expr<L> AST
                                     ├── .try_map_literals(...)   [Pre-parse domain predicates once at compile time]
                                     ├── .partial_eval(...)       [Fold known static flags & prune dead branches]
                                     ├── .simplify()              [De Morgan, idempotence, complement, absorption]
                                     ├── .optimize_by_cost(...)   [Push O(1) checks ahead of expensive regex / I/O!]
                                     ├── .to_nnf() / .to_dnf()    [Expand into OR-of-AND clauses for SQL / indexes]
                                     └── .into_vm()               [Compile optimized plan into flat Bytecode VM]
```

---

## Power Features & Recipes

### 1. Pre-Compile Domain Predicates + Cost-Based Short-Circuit Optimization

Just like a database query planner, `optimize_by_cost` reorders commutative `AND` and `OR` chains so cheap `O(1)` checks execute first and **short-circuit expensive regex or I/O checks**:

```rust
use eles::compile;

enum Predicate {
	MinId(u64),         // cost = 1   (fast integer check)
	HasTag(String),     // cost = 5   (short string lookup)
	BodyMatches(String) // cost = 500 (expensive full-text scan)
}

let vm = compile(r#"body:"connection reset" && tag:network && id>10000"#)
	.unwrap()
	.simplify()
	.try_map_literals(|lit| -> Result<Predicate, &'static str> {
		if let Some(n) = lit.strip_prefix("id>") {
			Ok(Predicate::MinId(n.parse().map_err(|_| "bad id")?))
		} else if let Some(t) = lit.strip_prefix("tag:") {
			Ok(Predicate::HasTag(t.to_owned()))
		} else if let Some(pat) = lit.strip_prefix("body:") {
			Ok(Predicate::BodyMatches(pat.to_owned()))
		} else {
			Err("unknown filter")
		}
	})
	.unwrap()
	.optimize_by_cost(|pred| match pred {
		Predicate::MinId(_) => 1,
		Predicate::HasTag(_) => 5,
		Predicate::BodyMatches(_) => 500,
	})
	.into_vm();

// `Predicate::MinId(10000)` now runs FIRST — rows with `id <= 10000` skip `HasTag` and `BodyMatches` in O(1)!
let hit = vm.eval_infallible(|pred| match pred {
	Predicate::MinId(min) => 42 > *min,
	Predicate::HasTag(_) | Predicate::BodyMatches(_) => unreachable!("short-circuited!"),
});
assert!(!hit);
```

### 2. 64-Row Bit-Parallel Evaluation (`eval_mask_u64`)

When filtering large in-memory tables, column stores, or ECS archetypes, evaluate **64 items simultaneously** in a single `u64` register pass (`bit i` = row `i`). Even in bitmask mode, `AND` short-circuits entire subtrees when all 64 lanes become `0`, and `OR` short-circuits when all 64 lanes become `u64::MAX`:

```rust
use eles::compile_vm;

let vm = compile_vm("active && (( premium || trial )) && !! banned").unwrap();

let matched_64_rows: u64 = vm.eval_mask_u64(|col| match col.as_ref() {
	"active"  => 0b1111_0011,
	"premium" => 0b0101_0001,
	"trial"   => 0b0010_0010,
	"banned"  => 0b0100_0000,
	_ => 0,
});

assert_eq!(matched_64_rows, 0b0011_0011);
```

### 3. Partial Evaluation & Disjunctive Normal Form (`to_dnf`) for SQL / Index Queries

Fold statically known environment predicates with `partial_eval`, or expand a complex nested query into flat `OR`-of-`AND` [`Dnf`] clauses (automatically eliminating `A && !A` contradictions) to drive database index scans:

```rust
use eles::compile;

let expr = compile("(( region:jp || region:us )) && (( tier:pro && !! legacy ))").unwrap();
let dnf = expr.to_dnf();
// Produces 2 conjunctive index probes:
//   Clause 1: +region:jp  AND +tier:pro AND -legacy
//   Clause 2: +region:us  AND +tier:pro AND -legacy
assert_eq!(dnf.clauses.len(), 2);
```

### 4. User-Friendly Caret (`^`) Error Diagnostics

Return clear, Unicode-column-aware syntax feedback straight to your CLI or search UI:

```rust
use eles::compile;

let query = "tag:rust && (( stars>100 || active";
let err = compile(query).unwrap_err();
println!("{}", err.format_diagnostic(query));
// tag:rust && (( stars>100 || active
//             ^^ unmatched opening parenthesis
```

### 5. Customizable Syntax Presets (`ElesOption`)

| Preset / Builder | Grouping | Operators | Extras |
| --- | --- | --- | --- |
| `ElesOption::default()` | `(( ... ))` *(preserves single `(` in `fn(x)`)* | `&&`, `\|\|`, `^^`, `!!` | Attached parens & `"..."` quotes enabled |
| `ElesOption::search_query()` | `( ... )` *(still preserves `fn(x)`!)* | `AND`, `OR`, `XOR`, `NOT` *(case-insensitive)* | **Implicit `AND`**, `-` / `!` prefix negation, `"..."` quotes |
| `ElesOption::keyword_style()` | `( ... )` | `AND`, `OR`, `XOR`, `NOT` *(case-insensitive)* | Joins multi-word unquoted literals between keywords |
| `ElesOption::c_style_single_parens()` | `( ... )` | `&&`, `\|\|`, `^`, `!` | Attached parens & `"..."` quotes enabled |
| `ElesOption::new(...)` | Any custom strings (e.g. `[ ... ]`) | Any custom strings or emoji | Fully configurable via `.with_*` builders |

---

## Examples

- [`examples/simplest.rs`](examples/simplest.rs) — Minimal one-liner evaluation
- [`examples/basic.rs`](examples/basic.rs) — Fallible domain parser propagating custom `anyhow` errors
- [`examples/change_logical_operation_tokens.rs`](examples/change_logical_operation_tokens.rs) — Custom bracket & emoji operators (`[ 🆗 or 🆖 ] ⚖️ [ 🍣 and 🍵 ]`)
- [`examples/practical_use_case.rs`](examples/practical_use_case.rs) — Short-circuiting `is_exists(key) && key > 3.0` query over a key-value store

## License

- [MIT](LICENSE.md)

## Author

- USAGI.NETWORK / Usagi Ito <https://usagi.network/>
