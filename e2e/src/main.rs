//! Compares inventory routes at a candidate and reference HTTP endpoint.

mod comparison;

use std::{
	io::{self, Write},
	process::ExitCode,
	time::Duration,
};

use comparison::{compare, load_inventory, parse_base, plan, write_error_chain, Side};
use reqwest::{redirect::Policy, Client};
use thiserror::Error;

const USAGE: &str = "Usage: e2e <candidate-base> <reference-base> [route]\n\
Use origins for host routes, /edu.<college>/ bases for campus routes, or /v1/ bases for legacy routes.\n\
The optional route is an inventory ID or path such as /ping or /food/menu/:cafeId.";

#[derive(Debug, Error)]
enum Error {
	#[error("{USAGE}")]
	Arguments,
	#[error("arguments must be valid Unicode")]
	ArgumentEncoding,
	#[error(transparent)]
	Plan(#[from] comparison::PlanError),
	#[error("could not configure HTTP client: {0}")]
	Client(#[from] reqwest::Error),
	#[error("could not write comparison output: {0}")]
	Output(#[from] io::Error),
}

#[tokio::main]
async fn main() -> ExitCode {
	#[expect(
		clippy::disallowed_methods,
		reason = "the executable reads its own command-line arguments"
	)]
	let args = std::env::args_os()
		.skip(1)
		.map(|arg| arg.into_string().map_err(|_| Error::ArgumentEncoding))
		.collect::<Result<Vec<_>, _>>();
	let result = match args {
		Ok(args) => run(&args).await,
		Err(error) => Err(error),
	};
	match result {
		Ok(true) => ExitCode::SUCCESS,
		Ok(false) => ExitCode::FAILURE,
		Err(error) => {
			if write_error_chain(io::stderr().lock(), &error).is_err() {
				return ExitCode::FAILURE;
			}
			ExitCode::FAILURE
		}
	}
}

async fn run(args: &[String]) -> Result<bool, Error> {
	let (candidate, reference, filter) = match args {
		[help] if help == "--help" || help == "-h" => {
			writeln!(io::stdout().lock(), "{USAGE}")?;
			return Ok(true);
		}
		[candidate, reference] => (candidate, reference, None),
		[candidate, reference, filter] => (candidate, reference, Some(filter.as_str())),
		_ => return Err(Error::Arguments),
	};
	let candidate = parse_base(Side::Candidate, candidate)?;
	let reference = parse_base(Side::Reference, reference)?;
	let inventory = load_inventory()?;
	let plan = plan(&inventory, &candidate, &reference, filter)?;
	let client = Client::builder()
		.redirect(Policy::none())
		.timeout(Duration::from_secs(20))
		.user_agent(concat!(
			env!("CARGO_PKG_NAME"),
			"/",
			env!("CARGO_PKG_VERSION")
		))
		.build()?;
	Ok(compare(&client, &plan, io::stdout().lock()).await?)
}
