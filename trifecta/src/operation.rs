//! Invocation, stage errors, and facts about the returned value.
//!
//! Application code invokes an operation with a prepared request. The
//! operation delegates to its assembled pipeline or to a selected operation.

use core::{error::Error as StdError, fmt};
use std::sync::Arc;

use trifecta_client::{MaybeSend, MaybeSync};

use crate::pipeline::{Run, Selector};

/// The stage that failed and its cause converted to the application's error.
#[derive(Debug)]
pub enum Error<E> {
	/// The source could not fetch the data required for the conversion.
	Source(E),
	/// The transform could not convert the fetched response.
	Transformation(E),
}

#[expect(
	clippy::todo,
	unused_variables,
	reason = "Signatures for types review, rubric E3"
)]
impl<E: fmt::Display> fmt::Display for Error<E> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		todo!()
	}
}

#[expect(clippy::todo, reason = "Signature for types review, rubric E3")]
impl<E: StdError + 'static> StdError for Error<E> {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		todo!()
	}
}

/// How the invocation participated in caching.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheStatus {
	/// The operation ran a pipeline configured without a cache.
	Disabled,
	/// The caller used the entry point that skips the cache.
	Bypassed,
}

/// A failure the operation recovered from while producing a value.
#[derive(Debug)]
pub enum ToleratedFailure<E> {
	/// The source continued after an optional part failed.
	Source(E),
}

/// Execution facts that accompany a successful value.
#[derive(Debug)]
#[allow(dead_code, reason = "Fields for the types review draft")]
pub struct Observations {
	cache_status: CacheStatus,
}

impl Observations {
	/// Returns how the invocation participated in caching.
	#[must_use]
	#[expect(clippy::todo, reason = "Signature for types review, rubric E3")]
	pub fn cache_status(&self) -> CacheStatus {
		todo!()
	}
}

/// The domain value and execution facts from the same invocation.
#[derive(Debug)]
#[allow(dead_code, reason = "Fields for the types review draft")]
pub struct Outcome<T, E> {
	value: T,
	observations: Observations,
	tolerated: Vec<ToleratedFailure<E>>,
}

#[expect(
	clippy::todo,
	unused_variables,
	reason = "Signatures for types review, rubric E3"
)]
impl<T, E> Outcome<T, E> {
	/// Borrows the domain value produced by the pipeline.
	pub fn value(&self) -> &T {
		todo!()
	}

	/// Borrows the execution facts associated with the value.
	pub fn observations(&self) -> &Observations {
		todo!()
	}

	/// Borrows the failures the pipeline recovered from, in encounter order.
	pub fn tolerated_failures(&self) -> &[ToleratedFailure<E>] {
		todo!()
	}

	/// Returns the value, execution facts, and tolerated failures.
	pub fn into_parts(self) -> (T, Observations, Vec<ToleratedFailure<E>>) {
		todo!()
	}

	/// Transforms the value while retaining its execution facts and failures.
	pub fn map<U>(self, map: impl FnOnce(T) -> U) -> Outcome<U, E> {
		todo!()
	}
}

/// An assembled operation for request `P`, value `T`, and application error `E`.
///
/// Cloning shares the same pipeline and client. The application can retain
/// this type as it adds caching to its pipeline.
pub struct Operation<P, T, E> {
	run: Arc<dyn Run<P, T, E>>,
}

impl<P, T, E> Clone for Operation<P, T, E> {
	fn clone(&self) -> Self {
		Self {
			run: Arc::clone(&self.run),
		}
	}
}

#[expect(
	clippy::todo,
	unused_variables,
	reason = "Signatures for types review, rubric E3"
)]
impl<P, T, E> Operation<P, T, E>
where
	P: MaybeSend + MaybeSync + 'static,
	T: MaybeSend + MaybeSync + 'static,
	E: StdError + MaybeSend + MaybeSync + 'static,
{
	/// Assembles an operation that delegates to an operation owned by the selector.
	pub fn from_selector(selector: impl Selector<P, T, E> + 'static) -> Self {
		todo!()
	}

	/// Runs the pipeline and returns the value with the facts about its execution.
	///
	/// An uncached pipeline lends its bare client to the source.
	///
	/// # Errors
	///
	/// Returns the first terminal source or transform error, with its stage.
	pub async fn perform(&self, request: P) -> Result<Outcome<T, E>, Error<E>> {
		todo!()
	}

	/// Runs the source and transform with the bare client, skipping the cache.
	///
	/// # Errors
	///
	/// Returns the first terminal source or transform error, with its stage.
	pub async fn perform_bypassing_cache(&self, request: P) -> Result<Outcome<T, E>, Error<E>> {
		todo!()
	}
}
