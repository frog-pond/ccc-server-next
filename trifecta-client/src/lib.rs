//! The transport contract shared by Trifecta sources and their clients.
//!
//! A source calls [`Client::send`] when it needs one response. Native and
//! Worker entry points supply clients that perform the exchange using their
//! own runtimes. Tests can supply clients that return fixtures.

use core::{error::Error, future::Future};
use std::sync::Arc;

/// Values that may move between threads on a native executor.
///
/// A Worker runs its futures locally, so the WebAssembly bound admits values
/// that cannot move between threads.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}

#[cfg(not(target_arch = "wasm32"))]
impl<T: ?Sized + Send> MaybeSend for T {}

/// Values that the single-threaded Worker can use, including non-`Send` values.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}

#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// Values whose references may cross threads on a native executor.
///
/// Worker references stay on the same thread, so WebAssembly has no additional
/// bound.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSync: Sync {}

#[cfg(not(target_arch = "wasm32"))]
impl<T: ?Sized + Sync> MaybeSync for T {}

/// Values that the single-threaded Worker can borrow, including non-`Sync` values.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSync {}

#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSync for T {}

/// Performs one request and returns the transport's complete response.
///
/// Sources can use any client that implements the request and response types
/// they need. HTTP clients must return redirects without following them. They
/// return received responses regardless of status, including 304, 429, and
/// 503, so the caller can handle conditional requests and backoff (#445).
/// Transport errors must omit the request URL, including in nested causes.
pub trait Client: MaybeSend + MaybeSync {
	/// The prepared transport request, consumed when sent.
	type Request;

	/// The complete transport response returned to the source.
	type Response;

	/// The transport failure returned when the response cannot be delivered.
	/// A received response of any status is a response, not an error.
	type Error: Error;

	/// Sends one request and returns its response for the source to interpret.
	///
	/// # Errors
	///
	/// Returns the client's error if it cannot send the request or deliver the
	/// complete response.
	fn send(
		&self,
		request: Self::Request,
	) -> impl Future<Output = Result<Self::Response, Self::Error>> + MaybeSend;
}

impl<C: Client + ?Sized> Client for Arc<C> {
	type Request = C::Request;
	type Response = C::Response;
	type Error = C::Error;

	fn send(
		&self,
		request: Self::Request,
	) -> impl Future<Output = Result<Self::Response, Self::Error>> + MaybeSend {
		self.as_ref().send(request)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use core::{
		convert::Infallible,
		task::{Context, Poll, Waker},
	};
	use wasm_bindgen_test::wasm_bindgen_test;

	struct Echo;

	impl Client for Echo {
		type Request = u8;
		type Response = u8;
		type Error = Infallible;

		fn send(&self, request: u8) -> impl Future<Output = Result<u8, Infallible>> + MaybeSend {
			core::future::ready(Ok(request))
		}
	}

	#[wasm_bindgen_test(unsupported = test)]
	fn client_returns_a_concrete_future() {
		fn check_future<F: Future + MaybeSend>(future: F) -> F {
			future
		}

		let client = Arc::new(Echo);
		let mut future = core::pin::pin!(check_future(client.send(42)));
		let mut context = Context::from_waker(Waker::noop());
		assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(Ok(42)));
	}

	#[wasm_bindgen_test(unsupported = test)]
	fn markers_accept_values_supported_by_the_executor() {
		fn assert_supported<T: MaybeSend + MaybeSync>(_: &T) {}

		#[cfg(not(target_arch = "wasm32"))]
		assert_supported(&std::sync::Arc::new(42));
		#[cfg(target_arch = "wasm32")]
		assert_supported(&std::rc::Rc::new(42));
	}
}
