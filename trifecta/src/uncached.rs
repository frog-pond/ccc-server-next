//! Assembly of a pipeline that lends its bare client to the source.
//!
//! Application setup supplies the client, source and transform. Assembly
//! checks the interfaces between them before exposing an operation.

use core::{error::Error, fmt};

use trifecta_client::{Client, MaybeSend, MaybeSync};

use crate::{
	operation::{self, CacheStatus, Failure, Operation, Outcome, ToleratedFailure},
	pipeline::{Run, RunFuture},
	source::Source,
	transform::Transform,
};

/// The client, source, and transform for a pipeline without a cache.
pub struct Pipeline<C, S, X> {
	client: C,
	source: S,
	transform: X,
}

impl<C, S, X> fmt::Debug for Pipeline<C, S, X> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.debug_struct("Pipeline").finish_non_exhaustive()
	}
}

impl<C: Client + 'static, S: 'static, X: 'static> Pipeline<C, S, X> {
	/// Collects the components for assembly by [`Self::into_operation`].
	///
	/// To share a client among pipelines, pass a clone of the client or of an
	/// [`Arc`](std::sync::Arc) containing it.
	pub fn new(client: C, source: S, transform: X) -> Self {
		Self {
			client,
			source,
			transform,
		}
	}

	/// Checks component compatibility and erases the pipeline into an operation.
	///
	/// The source must accept the client, the transform must accept the source
	/// response, and both stage errors must convert into the operation error.
	///
	/// ```no_run
	/// use std::convert::Infallible;
	/// use trifecta::{operation::Operation, source::Source, transform::Transform, uncached::Pipeline};
	/// use trifecta_client::Client;
	///
	/// fn assemble<C: Client + 'static>(
	///     client: C,
	///     source: impl Source<(), C, Response = u8, Error = Infallible> + 'static,
	///     transform: impl Transform<(), u8, u8, Error = Infallible> + 'static,
	/// ) -> Operation<(), u8, Infallible> {
	///     Pipeline::new(client, source, transform).into_operation()
	/// }
	/// ```
	///
	/// A source can retain a tolerated failure when a later request fails:
	///
	/// ```
	/// use trifecta::source::Failed;
	///
	/// let failed = Failed { cause: "scores unavailable", tolerated: vec!["live stats unavailable"] };
	/// assert_eq!(failed.tolerated, ["live stats unavailable"]);
	/// ```
	///
	/// The transform must accept the source's response:
	///
	/// ```compile_fail,E0277
	/// use std::convert::Infallible;
	/// use trifecta::{operation::Operation, source::Source, transform::Transform, uncached::Pipeline};
	/// use trifecta_client::Client;
	///
	/// fn assemble<C: Client + 'static>(
	///     client: C,
	///     source: impl Source<(), C, Response = u8, Error = Infallible> + 'static,
	///     transform: impl Transform<(), String, u8, Error = Infallible> + 'static,
	/// ) -> Operation<(), u8, Infallible> {
	///     Pipeline::new(client, source, transform).into_operation()
	/// }
	/// ```
	///
	/// Every stage's error must convert to the operation's error:
	///
	/// ```compile_fail,E0277
	/// use std::convert::Infallible;
	/// use trifecta::{operation::Operation, source::Source, transform::Transform, uncached::Pipeline};
	/// use trifecta_client::Client;
	///
	/// fn assemble<C: Client + 'static>(
	///     client: C,
	///     source: impl Source<(), C, Response = u8, Error = Infallible> + 'static,
	///     transform: impl Transform<(), u8, u8, Error = std::fmt::Error> + 'static,
	/// ) -> Operation<(), u8, Infallible> {
	///     Pipeline::new(client, source, transform).into_operation()
	/// }
	/// ```
	///
	/// This also applies to the source's error:
	///
	/// ```compile_fail,E0277
	/// use std::convert::Infallible;
	/// use trifecta::{operation::Operation, source::Source, transform::Transform, uncached::Pipeline};
	/// use trifecta_client::Client;
	///
	/// fn assemble<C: Client + 'static>(
	///     client: C,
	///     source: impl Source<(), C, Response = u8, Error = std::fmt::Error> + 'static,
	///     transform: impl Transform<(), u8, u8, Error = Infallible> + 'static,
	/// ) -> Operation<(), u8, Infallible> {
	///     Pipeline::new(client, source, transform).into_operation()
	/// }
	/// ```
	///
	/// A source that accepts one client type need not accept another:
	///
	/// ```compile_fail,E0277
	/// use std::convert::Infallible;
	/// use trifecta::{operation::Operation, source::Source, transform::Transform, uncached::Pipeline};
	/// use trifecta_client::Client;
	///
	/// fn assemble<C: Client + 'static, D: Client + 'static>(
	///     client: C,
	///     source: impl Source<(), D, Response = u8, Error = Infallible> + 'static,
	///     transform: impl Transform<(), u8, u8, Error = Infallible> + 'static,
	/// ) -> Operation<(), u8, Infallible> {
	///     Pipeline::new(client, source, transform).into_operation()
	/// }
	/// ```
	pub fn into_operation<P, T, E>(self) -> Operation<P, T, E>
	where
		P: MaybeSend + MaybeSync + 'static,
		T: MaybeSend + MaybeSync + 'static,
		E: Error + MaybeSend + MaybeSync + 'static + From<S::Error> + From<X::Error>,
		S: Source<P, C>,
		X: Transform<P, S::Response, T>,
	{
		Operation::new(self)
	}
}

impl<C, S, X> Pipeline<C, S, X> {
	async fn execute<P, T, E>(
		&self,
		request: P,
		cache_status: CacheStatus,
	) -> Result<Outcome<T, E>, operation::Error<E>>
	where
		C: Client,
		P: MaybeSend + MaybeSync,
		S: Source<P, C>,
		X: Transform<P, S::Response, T>,
		E: From<S::Error> + From<X::Error>,
	{
		let fetched = self
			.source
			.fetch(&self.client, &request)
			.await
			.map_err(|failed| operation::Error {
				failure: Failure::Source(failed.cause.into()),
				tolerated: source_failures(failed.tolerated),
			})?;
		let tolerated = source_failures(fetched.tolerated);
		match self.transform.transform(&request, &fetched.response) {
			Ok(value) => Ok(Outcome::new(value, cache_status, tolerated)),
			Err(error) => Err(operation::Error {
				failure: Failure::Transformation(error.into()),
				tolerated,
			}),
		}
	}
}

fn source_failures<S, E: From<S>>(failures: Vec<S>) -> Vec<ToleratedFailure<E>> {
	failures
		.into_iter()
		.map(|error| ToleratedFailure::Source(error.into()))
		.collect()
}

impl<C, S, X, P, T, E> Run<P, T, E> for Pipeline<C, S, X>
where
	C: Client,
	P: MaybeSend + MaybeSync + 'static,
	S: Source<P, C>,
	X: Transform<P, S::Response, T>,
	T: 'static,
	E: From<S::Error> + From<X::Error> + 'static,
{
	fn run(&self, request: P) -> RunFuture<'_, T, E> {
		Box::pin(self.execute(request, CacheStatus::Disabled))
	}

	fn run_bypassing_cache(&self, request: P) -> RunFuture<'_, T, E> {
		Box::pin(self.execute(request, CacheStatus::Bypassed))
	}
}
