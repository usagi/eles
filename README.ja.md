[![github]](https://github.com/usagi/eles)&ensp;[![crates-io]](https://crates.io/crates/eles)&ensp;[![docs-rs]](https://docs.rs/eles)&ensp;[![ci]](https://github.com/usagi/eles/actions/workflows/ci.yml)

[github]: https://img.shields.io/badge/github-8da0cb?style=for-the-badge&labelColor=555555&logo=github
[crates-io]: https://img.shields.io/badge/crates.io-fc8d62?style=for-the-badge&labelColor=555555&logo=rust
[docs-rs]: https://img.shields.io/badge/docs.rs-66c2a5?style=for-the-badge&labelColor=555555&logo=docs.rs
[ci]: https://img.shields.io/github/actions/workflow/status/usagi/eles/ci.yml?style=for-the-badge&labelColor=555555&logo=githubactions&label=CI

[English (README.md)](https://github.com/usagi/eles/blob/main/README.md) | **日本語**

# `eles` — Extensible Logical Expression Solver

**任意のドメイン判定関数（Bring-Your-Own-Atom）に、ブール代数・検索バー構文・代数最適化・ジャンプ付きフラット Bytecode VM・64行ビット並列評価を後付けする、外部依存ゼロ・`#![no_std]` (`alloc`) の論理式クエリエンジン。**

既存のパーサ・式評価ライブラリには、実務上ちょうど面倒な空白地帯があります：
- **汎用パーサコンビネータ（`nom`, `winnow`, `chumsky`, `pest` 等）**: タグ検索やフィルタ条件に `AND` / `OR` / `NOT` と括弧を足したいだけなのに、字句解析・優先順位・クォート処理・AST 評価器をゼロから組む必要があります。
- **固定式エバリュエータ（`evalexpr` 等）**: ライブラリ側が決めた数値・文字列・変数構文に縛られ、既存の独自構文（`tag:rust`, `is_exists(abc)`, 正規表現, 日本語キーワード等）をそのまま葉にできません。

**`eles` は「葉（1つの条件）の判定クロージャだけ渡せば、残りの論理クエリ処理と最適化はすべて引き受ける」** ことに特化したクレートです。

---

## 3行で「GitHub / Google 風の検索バー」を実装する

空白区切りの **暗黙 `AND`**、大文字小文字を問わない `AND` / `OR` / `XOR` / `NOT`、`-` / `!` プレフィックス否定、`( ... )` グルーピング、`"` によるフレーズ保護を備えた検索エンジンを **たった3行** で組み込めます：

```rust
use eles::{ElesOption, compile_vm_with};

let vm = compile_vm_with(r#"rust (wasm OR nostd) -legacy "zero copy""#, ElesOption::search_query()).unwrap();
let matches = vm.eval_infallible(|term| my_document.contains(term.as_ref()));
```

---

## 他の手法との比較

| 機能・特性 | `eles` (`v2.0`) | 汎用パーサ (`winnow` / `pest`) | 固定評価器 (`evalexpr`) |
| --- | :---: | :---: | :---: |
| 任意の独自構文（`tag:x`, `fn(a, b)`, 日本語, 絵文字）をそのまま葉にする | **クロージャ1つで即対応** | 文法定義から自作 | 固定文法のみ |
| 外部依存 / `#![no_std]` (`alloc`) / `#![forbid(unsafe_code)]` | **依存ゼロ・`no_std`・完全 Safe** | 構成次第 | `std` + 複数依存 |
| ゼロコピー `&'a str` スキャン ＆ 再帰ゼロのフラット Bytecode VM | **○（2万段ネストでもスタック消費一定）** | 自作が必要 | 再帰ツリー走査 |
| 64件同時ビット並列評価 (`eval_mask_u64`) | **○（1命令で64行を一括演算＆短絡）** | 自作が必要 | × |
| ブール代数簡約・部分評価・**コスト順短絡並べ替え（Predicate Pushdown）** | **○ (`simplify`, `optimize_by_cost`)** | 自作が必要 | × |
| 否定標準形 (`to_nnf`) / 選言標準形 (`to_dnf`) への展開（SQL / インデックス変換用） | **○** | 自作が必要 | × |
| Google / GitHub 風検索クエリモード（暗黙 `AND`・`-除外`・`"フレーズ"`） | **1行プリセット搭載** | 自作が必要 | × |
| バイト位置 `Span` ＆ マルチバイト対応キャレット（`^`）エラー診断 | **標準内蔵** | 別クレートが必要 | 簡易表示のみ |

---

## アーキテクチャ概要

```text
入力クエリ (&'a str)
  │
  ├─► [高速直行パス] ゼロコピー Cow<'a, str> スキャナ ──► 非再帰 Arena ──► フラット Bytecode VM (CompiledExpr)
  │                                                                          ├── .eval(...) / .eval_infallible(...)  [O(1) 短絡ジャンプ]
  │                                                                          └── .eval_mask_u64(...)                 [1命令で64行同時評価！]
  │
  └─► [クエリプランナパス] compile() ──► Expr<L> AST
                                          ├── .try_map_literals(...)  [クエリコンパイル時に独自フィルタ型へ事前変換]
                                          ├── .partial_eval(...)      [実行前に確定している条件を定数畳み込み＆枝刈り]
                                          ├── .simplify()             [ド・モルガン、二重否定、冪等則、補元則、吸収則]
                                          ├── .optimize_by_cost(...)  [軽い O(1) 判定を先頭へ並べ替え、重い正規表現/I/Oを短絡回避！]
                                          ├── .to_nnf() / .to_dnf()   [OR-of-AND 節へ展開し SQL WHERE 句やインデックス検索へ変換]
                                          └── .into_vm()              [最適化済みプランをフラット Bytecode VM へコンパイル]
```

---

## 実戦レシピ・主要機能

### 1. 事前型変換 ＋ DBクエリプランナ式のコスト順短絡最適化 (`optimize_by_cost`)

文字列パースをクエリコンパイル時の1回だけで済ませつつ、`AND` / `OR` の交換則を利用して **コストの軽い判定（整数比較など）を自動的に左辺へ押し上げ、重い正規表現や I/O 判定を短絡スキップ** させます。

```rust
use eles::compile;

enum Predicate {
	MinId(u64),          // コスト = 1   (高速な整数比較)
	HasTag(String),      // コスト = 5   (短いタグ照合)
	BodyMatches(String), // コスト = 500 (重い全文スキャン)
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

// 最も軽い `MinId(10000)` が先頭に並べ替えられるため、`id <= 10000` の行では重い全文スキャンが一切呼ばれません！
let hit = vm.eval_infallible(|pred| match pred {
	Predicate::MinId(min) => 42 > *min,
	Predicate::HasTag(_) | Predicate::BodyMatches(_) => unreachable!("短絡スキップ済み！"),
});
assert!(!hit);
```

### 2. 64件同時ビット並列評価 (`eval_mask_u64`)

大量のインメモリレコード・カラムナデータ・ECS エンティティの検索では、各葉が 64 件分のビットマスク `u64`（`bit i` = `i` 行目の判定結果）を返すことで、**論理演算1回につき 64 行を 1 CPU 命令で一括評価** できます。しかも全64レーンが `0`（`AND`）または `u64::MAX`（`OR`）になった時点で右辺の部分木ごと `O(1)` 短絡ジャンプします。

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

### 3. 部分評価 (`partial_eval`) ＆ 選言標準形 (`to_dnf`) によるインデックス／SQL 変換

`to_dnf()` を使うと、複雑にネストした論理式を矛盾節（`A && !A`）除去済みの「`AND` 節の `OR` リスト（[`Dnf`]）」へ正規化でき、転置インデックスや SQL の `WHERE` 条件生成にそのまま利用できます。

```rust
use eles::compile;

let expr = compile("(( region:jp || region:us )) && (( tier:pro && !! legacy ))").unwrap();
let dnf = expr.to_dnf();
// 2つの積節に自動展開:
//   Clause 1: +region:jp AND +tier:pro AND -legacy
//   Clause 2: +region:us AND +tier:pro AND -legacy
assert_eq!(dnf.clauses.len(), 2);
```

### 4. 日本語幅にも対応したキャレット（`^`）構文エラー診断

検索窓でのユーザーの入力ミスを、文字単位の位置合わせ付きで分かりやすく表示できます：

```rust
use eles::compile;

let query = "日本語タグ && (( stars>100 || active";
let err = compile(query).unwrap_err();
println!("{}", err.format_diagnostic(query));
// 日本語タグ && (( stars>100 || active
//          ^^ unmatched opening parenthesis
```

### 5. 構文プリセットと柔軟なカスタマイズ (`ElesOption`)

| プリセット / ビルダ | 括弧 | 演算子 | 特徴 |
| --- | --- | --- | --- |
| `ElesOption::default()` | `(( ... ))` *(`is_exists(x)` 等の単一括弧を保護)* | `&&`, `\|\|`, `^^`, `!!` | 密着括弧 `((a && b))` ＆ `"..."` クォート対応 |
| `ElesOption::search_query()` | `( ... )` *(関数呼び出し `fn(x)` も自動判別で保護！)* | `AND`, `OR`, `XOR`, `NOT` *(大小文字不問)* | **暗黙 `AND`**・`-` / `!` プレフィックス否定・`"..."` フレーズ検索 |
| `ElesOption::keyword_style()` | `( ... )` | `AND`, `OR`, `XOR`, `NOT` *(大小文字不問)* | キーワード間の複数語リテラルを1つに結合 |
| `ElesOption::c_style_single_parens()` | `( ... )` | `&&`, `\|\|`, `^`, `!` | C/Rust ライクな単一括弧スタイル |
| `ElesOption::new(...)` | 任意の文字列（例: `[ ... ]`） | 任意の文字列・絵文字 | `.with_*` ビルダで細部までカスタマイズ可能 |

---

## サンプルコード

- [`examples/simplest.rs`](examples/simplest.rs) — 最小構成のワンライナー評価
- [`examples/basic.rs`](examples/basic.rs) — 独自の `anyhow` エラーを伝播させるドメインパーサ例
- [`examples/change_logical_operation_tokens.rs`](examples/change_logical_operation_tokens.rs) — 角括弧＆絵文字演算子（`[ 🆗 or 🆖 ] ⚖️ [ 🍣 and 🍵 ]`）へのカスタマイズ
- [`examples/practical_use_case.rs`](examples/practical_use_case.rs) — `is_exists(key) && key > 3.0` の短絡評価クエリ

## License

- [MIT](LICENSE.md)

## Author

- USAGI.NETWORK / Usagi Ito <https://usagi.network/>
