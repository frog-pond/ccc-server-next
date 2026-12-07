//! Invocation, stage errors, and facts about the returned value.
//!
//! Application code invokes an operation with a prepared request. The
//! operation delegates to its assembled pipeline or to a selected operation.

use core::{error::Error as StdError, fmt};
use std::sync::Arc;

use trifecta_client::{MaybeSend, MaybeSync};

use crate::pipeline::{Run, RunFuture, Selector};

/// The terminal failure and every failure tolerated before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error<E> {
	/// The stage and cause that stopped the operation.
	pub failure: Failure<E>,
	/// Earlier failures the operation tolerated, in encounter order.
	pub tolerated: Vec<ToleratedFailure<E>>,
}

/// The failed stage and its cause converted to the application's error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure<E> {
	/// The source could not fetch the data required for the conversion.
	Source(E),
	/// The transform could not convert the fetched response.
	Transformation(E),
}

impl<E> fmt::Display for Error<E> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(match self.failure {
			Failure::Source(_) => "pipeline source failed",
			Failure::Transformation(_) => "pipeline transform failed",
		})
	}
}

impl<E: StdError + 'static> StdError for Error<E> {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		match &self.failure {
			Failure::Source(error) | Failure::Transformation(error) => Some(error),
		}
	}
}

/// How the invocation participated in caching.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheStatus {
	/// The operation ran a pipeline configured without a cache.
	Disabled,
	/// The caller used the bypass entry point, even if the pipeline has no cache.
	Bypassed,
}

/// A failure that did not stop the operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToleratedFailure<E> {
	/// The source continued after an optional part failed.
	Source(E),
}

/// Execution facts that accompany a successful value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observations {
	cache_status: CacheStatus,
}

impl Observations {
	/// Returns how the invocation participated in caching.
	#[must_use]
	pub fn cache_status(&self) -> CacheStatus {
		self.cache_status
	}
}

/// The domain value and execution facts from the same invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome<T, E> {
	value: T,
	observations: Observations,
	tolerated: Vec<ToleratedFailure<E>>,
}

impl<T, E> Outcome<T, E> {
	pub(crate) fn new(
		value: T,
		cache_status: CacheStatus,
		tolerated: Vec<ToleratedFailure<E>>,
	) -> Self {
		Self {
			value,
			observations: Observations { cache_status },
			tolerated,
		}
	}

	/// Borrows the domain value produced by the pipeline.
	pub fn value(&self) -> &T {
		&self.value
	}

	/// Borrows the execution facts associated with the value.
	pub fn observations(&self) -> &Observations {
		&self.observations
	}

	/// Borrows the failures the pipeline recovered from, in encounter order.
	pub fn tolerated_failures(&self) -> &[ToleratedFailure<E>] {
		&self.tolerated
	}

	/// Returns the value, execution facts, and tolerated failures.
	pub fn into_parts(self) -> (T, Observations, Vec<ToleratedFailure<E>>) {
		(self.value, self.observations, self.tolerated)
	}

	/// Transforms the value while retaining its execution facts and failures.
	pub fn map<U>(self, map: impl FnOnce(T) -> U) -> Outcome<U, E> {
		Outcome {
			value: map(self.value),
			observations: self.observations,
			tolerated: self.tolerated,
		}
	}
}

/// An assembled operation for request `P`, value `T`, and application error `E`.
///
/// Cloning shares the same pipeline and client. The application can retain
/// this type as it adds caching to its pipeline.
pub struct Operation<P, T, E> {
	run: Arc<dyn Run<P, T, E>>,
}

impl<P, T, E> fmt::Debug for Operation<P, T, E> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.debug_struct("Operation").finish_non_exhaustive()
	}
}

impl<P, T, E> Operation<P, T, E> {
	pub(crate) fn new(run: impl Run<P, T, E> + 'static) -> Self {
		Self { run: Arc::new(run) }
	}
}

struct Selected<S>(S);

impl<P: 'static, T: 'static, E: 'static, S: Selector<P, T, E>> Run<P, T, E> for Selected<S> {
	fn run(&self, request: P) -> RunFuture<'_, T, E> {
		self.0.select(&request).run.run(request)
	}

	fn run_bypassing_cache(&self, request: P) -> RunFuture<'_, T, E> {
		self.0.select(&request).run.run_bypassing_cache(request)
	}
}

impl<P, T, E> Clone for Operation<P, T, E> {
	fn clone(&self) -> Self {
		Self {
			run: Arc::clone(&self.run),
		}
	}
}

impl<P, T, E> Operation<P, T, E>
where
	P: MaybeSend + MaybeSync + 'static,
	T: MaybeSend + MaybeSync + 'static,
	E: StdError + MaybeSend + MaybeSync + 'static,
{
	/// Assembles an operation that delegates to an operation owned by the selector.
	pub fn from_selector(selector: impl Selector<P, T, E> + 'static) -> Self {
		Self::new(Selected(selector))
	}

	/// Runs the pipeline and returns the value with the facts about its execution.
	///
	/// An uncached pipeline lends its bare client to the source.
	///
	/// # Errors
	///
	/// Returns the terminal source or transform error with its stage and all
	/// failures tolerated before it.
	pub async fn perform(&self, request: P) -> Result<Outcome<T, E>, Error<E>> {
		self.run.run(request).await
	}

	/// Runs the source and transform with the bare client, skipping the cache.
	///
	/// A successful outcome always reports [`CacheStatus::Bypassed`],
	/// including for a pipeline configured without a cache.
	///
	/// # Errors
	///
	/// Returns the terminal source or transform error with its stage and all
	/// failures tolerated before it.
	pub async fn perform_bypassing_cache(&self, request: P) -> Result<Outcome<T, E>, Error<E>> {
		self.run.run_bypassing_cache(request).await
	}
}
