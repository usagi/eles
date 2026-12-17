fn main() {
	let input = "true && (( false ^^ true && !! false )) || false";
	let r = eles::solve_infallible(input, |literal| literal.parse::<bool>().unwrap_or_default());
	println!("{r:?}");
}
