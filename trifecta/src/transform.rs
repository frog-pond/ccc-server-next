//! Synchronous conversion of a source response into a domain value.
//!
//! A pipeline calls the transform with the prepared request and a borrowed
//! response from its source. The transform does no I/O.

use core::error::Error;

use trifecta_client::{MaybeSend, MaybeSync};

/// Converts response `R` to domain value `T` using prepared request `P`.
///
/// The transform borrows the response so the pipeline can retain it for reuse
/// without copying it.
pub trait Transform<P, R, T>: MaybeSend + MaybeSync {
	/// The conversion error for a response that cannot produce a domain value.
	type Error: Error;

	/// Converts the response for this prepared request.
	///
	/// # Errors
	///
	/// Returns the transform's error if the response cannot be converted.
	fn transform(&self, request: &P, response: &R) -> Result<T, Self::Error>;
}
