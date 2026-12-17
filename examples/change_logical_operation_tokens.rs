use eles::{ElesOption, solve_infallible_with};

fn your_parser(input: &str) -> bool {
	matches!(input, "🆗" | "🍣" | "🍵")
}

fn main() {
	let args: Vec<String> = std::env::args().collect();
	if args.len() == 1 {
		println!("Usage: {} <your input>", args[0]);
		println!("\teg.: {} \"[ 🆗 or 🆖 ] ⚖️ [ 🍣 and 🍵 or 🙅‍♀️ ☕ ]\"", args[0]);
		println!("\n\tand more complex inputs implemented with your syntax parser.😃");
	} else {
		let your_user_input = args[1..].join(" ");
		let your_customized_logical_operation_tokens = ElesOption::new("[", "]", "and", "or", "⚖️", "🙅‍♀️", " ");
		let r = solve_infallible_with(&your_user_input, your_parser, your_customized_logical_operation_tokens);
		println!("{r:?}");
	}
}
