//! The upstream part of a pipeline fetch.
//!
//! Pipelines lend their client to a source for each fetch. The source sends
//! requests through that client and returns the response the transform needs.

use core::{error::Error, future::Future};

use trifecta_client::{Client, MaybeSend, MaybeSync};

/// The source response and the failures the source tolerated to produce it.
#[derive(Debug)]
pub struct Fetched<R, E> {
	/// The response to pass to the transform.
	pub response: R,
	/// Source errors for omitted parts, in encounter order.
	pub tolerated: Vec<E>,
}

impl<R, E> Fetched<R, E> {
	/// Records a fetched response when every required and optional part succeeded.
	#[expect(
		clippy::todo,
		unused_variables,
		reason = "Signature for types review, rubric E3"
	)]
	pub fn new(response: R) -> Self {
		todo!()
	}
}

/// Fetches upstream data for the application's prepared request `P`.
///
/// A source holds only its settings. It borrows the pipeline's client `C`
/// for each fetch, may send several requests, and decides what each response
/// status means for the resource.
pub trait Source<P, C: Client>: MaybeSend + MaybeSync {
	/// The response assembled for conversion, which may combine multiple exchanges.
	type Response;

	/// The source's error, either terminal or tolerated for an optional part.
	type Error: Error;

	/// Fetches the upstream data needed for this request using the lent client.
	///
	/// # Errors
	///
	/// Returns the source's error if a required part of the response cannot be
	/// obtained or used. Errors the source can tolerate are recorded in [`Fetched`].
	fn fetch(
		&self,
		client: &C,
		request: &P,
	) -> impl Future<Output = Result<Fetched<Self::Response, Self::Error>, Self::Error>> + MaybeSend;
}
