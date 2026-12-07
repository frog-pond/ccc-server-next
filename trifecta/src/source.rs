//! The upstream part of a pipeline fetch.
//!
//! Pipelines lend their client to a source for each fetch. The source sends
//! requests through that client and returns the response the transform needs.

use core::{error::Error, future::Future};

use trifecta_client::{Client, MaybeSend, MaybeSync};

/// The source response and the failures the source tolerated to produce it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched<R, E> {
	/// The response to pass to the transform.
	pub response: R,
	/// Source errors for omitted parts, in encounter order.
	pub tolerated: Vec<E>,
}

impl<R, E> Fetched<R, E> {
	/// Records a fetched response when every required and optional part succeeded.
	pub fn new(response: R) -> Self {
		Self {
			response,
			tolerated: Vec::new(),
		}
	}
}

/// A source failure and the errors it tolerated before it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed<E> {
	/// The terminal source error that stopped the fetch.
	pub cause: E,
	/// Source errors for omitted parts, in encounter order.
	pub tolerated: Vec<E>,
}

impl<E> Failed<E> {
	/// Records a source failure with no previously tolerated errors.
	pub fn new(cause: E) -> Self {
		Self {
			cause,
			tolerated: Vec::new(),
		}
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
	/// Returns [`Failed`] if a required part cannot be obtained or used. Both
	/// [`Fetched`] and [`Failed`] retain previously tolerated errors.
	#[expect(
		clippy::type_complexity,
		reason = "The signature shows the distinct success and failure records returned to the pipeline"
	)]
	fn fetch(
		&self,
		client: &C,
		request: &P,
	) -> impl Future<Output = Result<Fetched<Self::Response, Self::Error>, Failed<Self::Error>>> + MaybeSend;
}
