use anyhow::{Result, anyhow};
use eles::solve;

fn just_basic_your_parser(input: &str) -> Result<bool> {
	match input {
		"true" => Ok(true),
		"false" => Ok(false),
		x if x.eq_ignore_ascii_case("true") => Err(anyhow!(r#"Syntax error: {x:?}; "true" maybe?😆"#)),
		x if x.eq_ignore_ascii_case("false") => Err(anyhow!(r#"Syntax error: {x:?}; "false" maybe?😆"#)),
		_ => Err(anyhow!("Syntax error: {input:?}.😭")),
	}
}

fn main() {
	let args: Vec<String> = std::env::args().collect();
	if args.len() == 1 {
		println!("Usage: {} <your input>", args[0]);
		println!("\teg.: {} true", args[0]);
		println!("\teg.: {} false", args[0]);
		println!("\teg.: {} \"true && false\"", args[0]);
		println!("\teg.: {} truE", args[0]);
		println!("\teg.: {} FALSe", args[0]);
		println!("\n\tand more complex inputs implemented with your syntax parser.😃");
	} else {
		let your_user_input = args[1..].join(" ");
		let r = solve(&your_user_input, just_basic_your_parser);
		println!("{r:?}");
	}
}
