use std::{collections::HashMap, sync::LazyLock};

use anyhow::{Context, Result, anyhow, bail};
use eles::solve;
use regex::Regex;

#[allow(dead_code)]
enum DatabaseValue {
	S(String),
	N(f64),
}

type Database = HashMap<String, DatabaseValue>;

static DATABASE: LazyLock<Database> = LazyLock::new(|| {
	let mut db = Database::new();
	db.insert(String::from("abc"), DatabaseValue::S(String::from("abc")));
	db.insert(String::from("abc.p"), DatabaseValue::N(std::f64::consts::PI));
	db.insert(String::from("def"), DatabaseValue::S(String::from("def")));
	db.insert(String::from("def.q"), DatabaseValue::N(std::f64::consts::SQRT_2));
	db
});

fn data_tester(input: &str) -> Result<bool> {
	const GTLT_PATTERN: &str = r"^(?P<lhs>.+)(?P<op>[><][=]?)(?P<rhs>.+)$";
	static GTLT: LazyLock<Regex> = LazyLock::new(|| Regex::new(GTLT_PATTERN).unwrap());

	if let Some(rest) = input.strip_prefix("is_exists(") {
		let key = rest.trim_end_matches(')').trim();
		let r = DATABASE.contains_key(key);
		println!("[debug] is_exists(key) -> {r:?}; key={key:?}");
		Ok(r)
	} else if let Some(captures) = GTLT.captures(input) {
		let lhs_key = captures.name("lhs").context("lhs error 1")?.as_str().trim();
		let lhs_val = DATABASE.get(lhs_key).context("lhs error 2")?;
		let DatabaseValue::N(lhs) = lhs_val else {
			bail!("lhs error 3");
		};

		let op = captures
			.name("op")
			.context("op error 1")?
			.as_str()
			.chars()
			.next()
			.context("op error 2")?;

		let rhs_match = captures.name("rhs");
		let rhs_str = rhs_match
			.with_context(|| format!("rhs error 1; rhs={rhs_match:?}"))?
			.as_str()
			.trim();
		let rhs = rhs_str.parse::<f64>().map_err(|_| anyhow!("rhs error 2; rhs={rhs_str:?}"))?;

		let r = match op {
			'>' => {
				println!("[debug] lhs > rhs -> {:?}; lhs={lhs:?} rhs={rhs:?}", *lhs > rhs);
				*lhs > rhs
			}
			'<' => {
				println!("[debug] lhs < rhs -> {:?}; lhs={lhs:?} rhs={rhs:?}", *lhs < rhs);
				*lhs < rhs
			}
			_ => bail!("operation error 1"),
		};
		Ok(r)
	} else {
		Err(anyhow!("syntax error 1; input={input:?}"))
	}
}

fn main() {
	let query = "(( is_exists(abc) && abc.p > 3.0 && abc.p < 4.0 )) || (( is_exists(missing) && missing.q > 1.0 ))";
	let r = solve(query, data_tester);
	println!("{r:?}");
}
