//! Native HTTP transport for Trifecta sources.
//!
//! A native entry point builds a [`ReqwestClient`] and supplies it to a
//! pipeline. The client sends requests through reqwest and returns buffered
//! HTTP responses for the source to interpret.

#![cfg(not(target_arch = "wasm32"))]

use core::{error::Error as StdError, fmt, mem};
use std::io;

use bytes::Bytes;
use http::{Request, Response};
use reqwest::{redirect::Policy, ClientBuilder, Proxy};
use trifecta_client::Client;

/// Sends requests through reqwest with redirects and its retry policy disabled.
///
/// Hyper can still resend a request that had not started on a stale pooled
/// connection.
///
/// Sending requires a Tokio runtime with I/O and time enabled. Polling a send
/// outside a Tokio runtime returns [`Error::NoRuntime`].
///
/// # Panics
///
/// Sending can panic on a Tokio runtime without I/O and time enabled.
#[derive(Clone)]
pub struct ReqwestClient {
	client: reqwest::Client,
}

impl fmt::Debug for ReqwestClient {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("ReqwestClient")
			.finish_non_exhaustive()
	}
}

impl ReqwestClient {
	/// Builds a transport from the entry point's settings.
	///
	/// Disables redirects, reqwest’s retry policy, system proxy discovery, and
	/// connection-level tracing, which could include credential headers.
	/// The entry point passes any proxies explicitly in `proxies`, in
	/// matching order. Proxy rules previously set on the builder are cleared.
	///
	/// By default reqwest trusts the system root certificates. On Linux, the
	/// root lookup follows `SSL_CERT_FILE` and `SSL_CERT_DIR`. The native
	/// entry point will pass roots explicitly when it first builds a client
	/// for a route.
	///
	/// # Errors
	/// Returns [`BuildError`] if reqwest cannot initialize the client.
	pub fn new(
		builder: ClientBuilder,
		proxies: impl IntoIterator<Item = Proxy>,
	) -> Result<Self, BuildError> {
		let builder = builder
			.redirect(Policy::none())
			.retry(reqwest::retry::never())
			.no_proxy()
			.connection_verbose(false);
		let client = proxies
			.into_iter()
			.fold(builder, ClientBuilder::proxy)
			.build()
			.map_err(|error| BuildError(Cause::new(error)))?;
		Ok(Self { client })
	}
}

impl Client for ReqwestClient {
	type Request = Request<()>;
	type Response = Response<Bytes>;
	type Error = Error;

	/// Sends an HTTP request and buffers the complete response.
	///
	/// # Panics
	///
	/// Panics if the active Tokio runtime lacks I/O or time support.
	async fn send(&self, request: Request<()>) -> Result<Response<Bytes>, Error> {
		tokio::runtime::Handle::try_current().map_err(|_| Error::NoRuntime)?;

		let request = reqwest::Request::try_from(request.map(|()| Bytes::new()))
			.map_err(|error| Error::Send(Cause::new(error)))?;
		let mut response = self
			.client
			.execute(request)
			.await
			.map_err(|error| Error::Send(Cause::new(error)))?;
		let status = response.status();
		let version = response.version();
		let headers = mem::take(response.headers_mut());
		let extensions = mem::take(response.extensions_mut());
		let body = response
			.bytes()
			.await
			.map_err(|error| Error::ReadBody(Cause::new(error)))?;

		let mut response = Response::new(body);
		*response.status_mut() = status;
		*response.version_mut() = version;
		*response.headers_mut() = headers;
		*response.extensions_mut() = extensions;
		Ok(response)
	}
}

/// Reqwest could not initialize the configured client.
#[derive(Debug)]
pub struct BuildError(Cause);

impl fmt::Display for BuildError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("HTTP client setup failed")
	}
}

impl StdError for BuildError {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		Some(&self.0)
	}
}

/// Why reqwest could not deliver a complete HTTP response.
///
/// Every HTTP status is returned to the caller if the response can be read.
#[derive(Debug)]
pub enum Error {
	/// The request was polled outside a Tokio runtime.
	NoRuntime,
	/// Reqwest could not prepare or send the request.
	Send(Cause),
	/// A response arrived, but reqwest could not read its complete body.
	ReadBody(Cause),
}

/// A transport failure classification safe to include in diagnostics.
///
/// Retains the transport category and the first I/O error kind in the source
/// chain. Raw diagnostics can contain URLs and are discarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cause {
	kind: CauseKind,
	io: Option<IoCause>,
}

/// A transport failure category suitable for structured diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CauseKind {
	/// Reqwest could not configure the client or prepare the request.
	Setup,
	/// The request or response exceeded a timeout.
	Timeout,
	/// Reqwest could not establish the connection.
	Connection,
	/// Reqwest could not read or decode the body.
	Body,
	/// Reqwest reported a failure outside the categories above.
	Other,
}

impl Cause {
	/// Returns the sanitized classification for diagnostics.
	#[must_use]
	pub fn kind(&self) -> CauseKind {
		self.kind
	}

	/// Returns the first I/O error kind in the reqwest source chain, if any.
	#[must_use]
	pub fn io_kind(&self) -> Option<io::ErrorKind> {
		self.io.map(IoCause::kind)
	}

	fn new(error: reqwest::Error) -> Self {
		let error = error.without_url();
		let kind = if error.is_builder() {
			CauseKind::Setup
		} else if error.is_timeout() {
			CauseKind::Timeout
		} else if error.is_connect() {
			CauseKind::Connection
		} else if error.is_body() || error.is_decode() {
			CauseKind::Body
		} else {
			CauseKind::Other
		};
		let io = core::iter::successors(error.source(), |&cause| cause.source()).find_map(|cause| {
			cause
				.downcast_ref::<io::Error>()
				.map(|error| IoCause(error.kind()))
		});
		Self { kind, io }
	}
}

impl fmt::Display for Cause {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(match self.kind {
			CauseKind::Setup => "reqwest could not configure the client or request",
			CauseKind::Timeout => "reqwest timed out",
			CauseKind::Connection => "reqwest could not connect",
			CauseKind::Body => "reqwest could not process the body",
			CauseKind::Other => "reqwest transport error",
		})
	}
}

impl StdError for Cause {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		self
			.io
			.as_ref()
			.map(|error| error as &(dyn StdError + 'static))
	}
}

/// The I/O classification from an HTTP failure, without its original message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoCause(io::ErrorKind);

impl IoCause {
	/// Returns the original I/O error kind.
	#[must_use]
	pub fn kind(self) -> io::ErrorKind {
		self.0
	}
}

impl fmt::Display for IoCause {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{}", self.0)
	}
}

impl StdError for IoCause {}

impl fmt::Display for Error {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(match self {
			Self::NoRuntime => "HTTP send requires a Tokio runtime",
			Self::Send(_) => "HTTP send failed",
			Self::ReadBody(_) => "HTTP body read failed",
		})
	}
}

impl StdError for Error {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		match self {
			Self::NoRuntime => None,
			Self::Send(cause) | Self::ReadBody(cause) => Some(cause),
		}
	}
}

#[cfg(test)]
mod tests {
	use core::{
		future::Future,
		pin::pin,
		task::{Context, Poll, Waker},
	};

	use reqwest::dns::{Name, Resolve, Resolving};

	use super::*;

	const SECRET_URL: &str = "https://example.invalid/path?key=fixture-secret";

	struct FailingResolver;

	impl Resolve for FailingResolver {
		fn resolve(&self, _: Name) -> Resolving {
			Box::pin(core::future::ready(Err(
				io::Error::new(io::ErrorKind::NotFound, SECRET_URL).into(),
			)))
		}
	}

	#[tokio::test]
	async fn transport_errors_strip_nested_urls_from_formatting_and_cause() {
		let client = ReqwestClient::new(ClientBuilder::new().dns_resolver(FailingResolver), [])
			.expect("client with test resolver");
		let outcome = client.client.get(SECRET_URL).send().await;
		let raw = outcome.expect_err("resolver refuses to resolve");
		let raw = raw.without_url();
		assert!(format!("{raw:?}").contains(SECRET_URL));

		let cause = Cause::new(raw);
		assert_eq!(cause.kind(), CauseKind::Connection);
		assert_safe_chain(&Error::Send(cause));
		assert_safe_chain(
			&client
				.send(Request::get(SECRET_URL).body(()).expect("request"))
				.await
				.expect_err("real send wraps the resolver error"),
		);
	}

	#[test]
	fn send_outside_tokio_returns_no_runtime() {
		let client = ReqwestClient::new(ClientBuilder::new(), []).expect("client");
		let request = Request::get(SECRET_URL).body(()).expect("request");
		let mut future = pin!(client.send(request));
		let mut context = Context::from_waker(Waker::noop());
		assert!(matches!(
			future.as_mut().poll(&mut context),
			Poll::Ready(Err(Error::NoRuntime))
		));
	}

	fn assert_safe_chain(error: &Error) {
		let cause = error
			.source()
			.and_then(|error| error.downcast_ref::<Cause>())
			.expect("sanitized typed cause");
		assert_eq!(cause.io_kind(), Some(io::ErrorKind::NotFound));
		let io = cause
			.source()
			.and_then(|error| error.downcast_ref::<IoCause>())
			.expect("sanitized I/O cause");
		assert_eq!(io.kind(), io::ErrorKind::NotFound);
		assert!(io.source().is_none());
		assert_redacted(error, *cause, *io);
	}

	fn assert_redacted(error: &Error, cause: Cause, io: IoCause) {
		let rendered = format!("{error} {error:?} {cause} {cause:?} {io} {io:?}");
		assert!(!rendered.contains(SECRET_URL));
		assert!(!rendered.contains("fixture-secret"));
		assert!(!error.to_string().contains(&cause.to_string()));
	}
}
