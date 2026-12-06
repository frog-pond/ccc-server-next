//! Dispatch from operations to their assembled pipelines.
//!
//! An operation calls its erased pipeline to fetch and transform a response.
//! A route with multiple upstream choices can supply a selector that borrows
//! the corresponding assembled operation.

use core::{future::Future, pin::Pin};

use trifecta_client::{MaybeSend, MaybeSync};

use crate::operation::{Error, Operation, Outcome};

#[cfg(not(target_arch = "wasm32"))]
type RunFuture<'a, T, E> =
	Pin<Box<dyn Future<Output = Result<Outcome<T, E>, Error<E>>> + Send + 'a>>;

#[cfg(target_arch = "wasm32")]
type RunFuture<'a, T, E> = Pin<Box<dyn Future<Output = Result<Outcome<T, E>, Error<E>>> + 'a>>;

#[allow(
	dead_code,
	reason = "The erased dispatch will be wired up after types review"
)]
pub(crate) trait Run<P, T, E>: MaybeSend + MaybeSync {
	fn run(&self, request: P) -> RunFuture<'_, T, E>;
	fn run_bypassing_cache(&self, request: P) -> RunFuture<'_, T, E>;
}

/// Chooses an assembled operation from a set it owns, without doing I/O.
///
/// A campus's `/news/:name` route uses the feed name to choose a WordPress or
/// RSS operation. Both operations return the same feed items type.
pub trait Selector<P, T, E>: MaybeSend + MaybeSync {
	/// Borrows the operation to run for the prepared request.
	///
	/// The selector assembles every available choice before serving requests.
	fn select(&self, request: &P) -> &Operation<P, T, E>;
}
