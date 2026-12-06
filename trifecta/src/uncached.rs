//! Assembly of a pipeline that lends its bare client to the source.
//!
//! Application setup supplies the client, source and transform. Assembly
//! checks the interfaces between them before exposing an operation.

use core::error::Error;

use trifecta_client::{Client, MaybeSend, MaybeSync};

use crate::{operation::Operation, source::Source, transform::Transform};

/// The client, source, and transform for a pipeline without a cache.
#[allow(dead_code, reason = "Fields for the types review draft")]
pub struct Pipeline<C, S, X> {
	client: C,
	source: S,
	transform: X,
}

impl<C: Client + 'static, S: 'static, X: 'static> Pipeline<C, S, X> {
	/// Collects the components for assembly by [`Self::into_operation`].
	#[expect(
		clippy::todo,
		unused_variables,
		reason = "Signature for types review, rubric E3"
	)]
	pub fn new(client: C, source: S, transform: X) -> Self {
		todo!()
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
	#[expect(clippy::todo, reason = "Signature for types review, rubric E3")]
	pub fn into_operation<P, T, E>(self) -> Operation<P, T, E>
	where
		P: MaybeSend + MaybeSync + 'static,
		T: MaybeSend + MaybeSync + 'static,
		E: Error + MaybeSend + MaybeSync + 'static + From<S::Error> + From<X::Error>,
		S: Source<P, C>,
		X: Transform<P, S::Response, T>,
	{
		todo!()
	}
}
