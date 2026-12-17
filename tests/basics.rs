use anyhow::{Result, anyhow};
use eles::solve;

fn basic_logical_output_parser(input: &str) -> Result<bool> {
	match input {
		"true" | "do your already parser -> true" => Ok(true),
		"false" | "do(your, already, parser) -> false" => Ok(false),
		sql if sql.to_lowercase().starts_with("select") => Err(anyhow!("I'm not a SQL.")),
		_ => Err(anyhow!("oops! your syntax {input} is something wrong.")),
	}
}

#[test]
fn just_true() {
	assert!(solve("true", basic_logical_output_parser).unwrap());
	assert!(solve("do your already parser -> true", basic_logical_output_parser).unwrap());
}

#[test]
fn just_false() {
	assert!(!solve("false", basic_logical_output_parser).unwrap());
	assert!(!solve("do(your, already, parser) -> false", basic_logical_output_parser).unwrap());
}

#[test]
fn err() {
	assert!(solve("something wrong syntax", basic_logical_output_parser).is_err());
	let r = solve("SELECT * FROM my_nyanko_pictures_folder;", basic_logical_output_parser);
	assert_eq!(r.unwrap_err().to_string(), "I'm not a SQL.");
}

#[test]
fn x_and_x() {
	assert!(solve("true && true", basic_logical_output_parser).unwrap());
	assert!(!solve("true && false", basic_logical_output_parser).unwrap());
	assert!(!solve("false && true", basic_logical_output_parser).unwrap());
	assert!(!solve("false && false", basic_logical_output_parser).unwrap());
}

#[test]
fn x_or_x() {
	assert!(solve("true || true", basic_logical_output_parser).unwrap());
	assert!(solve("true || false", basic_logical_output_parser).unwrap());
	assert!(solve("false || true", basic_logical_output_parser).unwrap());
	assert!(!solve("false || false", basic_logical_output_parser).unwrap());
}

#[test]
fn x_xor_x() {
	assert!(!solve("true ^^ true", basic_logical_output_parser).unwrap());
	assert!(solve("true ^^ false", basic_logical_output_parser).unwrap());
	assert!(solve("false ^^ true", basic_logical_output_parser).unwrap());
	assert!(!solve("false ^^ false", basic_logical_output_parser).unwrap());
}

#[test]
fn not() {
	assert!(!solve("!! true", basic_logical_output_parser).unwrap());
	assert!(solve("!! false", basic_logical_output_parser).unwrap());
	assert!(solve("true || !! true", basic_logical_output_parser).unwrap());
	assert!(solve("true || !! false", basic_logical_output_parser).unwrap());
	assert!(!solve("true && !! true", basic_logical_output_parser).unwrap());
	assert!(solve("true && !! false", basic_logical_output_parser).unwrap());
	assert!(!solve("(( true )) && !! true", basic_logical_output_parser).unwrap());
	assert!(solve("(( true )) && !! false", basic_logical_output_parser).unwrap());
	assert!(!solve("true && (( !! true  ))", basic_logical_output_parser).unwrap());
	assert!(solve("true && (( !! false ))", basic_logical_output_parser).unwrap());
}

#[test]
fn parentheses() {
	assert!(solve("(( true || true  )) && (( true  || true  ))", basic_logical_output_parser).unwrap());
	assert!(solve("(( true || false )) && (( true  || false ))", basic_logical_output_parser).unwrap());
	assert!(!solve("(( true || false )) && (( false || false ))", basic_logical_output_parser).unwrap());

	assert!(solve("(( true && true  )) || (( true  && true  ))", basic_logical_output_parser).unwrap());
	assert!(!solve("(( true && false )) || (( true  && false ))", basic_logical_output_parser).unwrap());
	assert!(!solve("(( true && false )) || (( false && false ))", basic_logical_output_parser).unwrap());
	assert!(
		solve(
			"(( (( true || true )) && (( false || false )) )) ^^ (( true && (( false || true )) ))",
			basic_logical_output_parser
		)
		.unwrap()
	);
}
