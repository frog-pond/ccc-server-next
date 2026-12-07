//! Native HTTP transport for Trifecta sources.
//!
//! A native entry point builds a [`ReqwestClient`] and supplies it to a
//! pipeline. The client sends requests through reqwest and returns buffered
//! HTTP responses for the source to interpret.

#![cfg(not(target_arch = "wasm32"))]

use core::{error::Error as StdError, fmt, mem};

use bytes::Bytes;
use http::{Request, Response};
use reqwest::{redirect::Policy, ClientBuilder, Proxy};
use trifecta_client::Client;

/// Sends requests through reqwest with redirects and automatic retries disabled.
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
	/// Disables redirects, automatic retries, system proxy discovery, and
	/// connection-level tracing, which could include credential headers.
	/// The entry point passes any proxies explicitly in `proxies`, in
	/// matching order. Proxy rules previously set on the builder are cleared.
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

	async fn send(&self, request: Request<()>) -> Result<Response<Bytes>, Error> {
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
	/// Reqwest could not prepare or send the request.
	Send(Cause),
	/// A response arrived, but reqwest could not read its complete body.
	ReadBody(Cause),
}

/// A transport failure classification safe to include in diagnostics.
///
/// This retains the error category. Raw reqwest diagnostics and their nested
/// causes can contain URLs, so neither is retained here.
#[derive(Debug)]
pub struct Cause {
	kind: CauseKind,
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
		Self { kind }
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

impl StdError for Cause {}

impl fmt::Display for Error {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(match self {
			Self::Send(_) => "HTTP send failed",
			Self::ReadBody(_) => "HTTP body read failed",
		})
	}
}

impl StdError for Error {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		match self {
			Self::Send(cause) | Self::ReadBody(cause) => Some(cause),
		}
	}
}

#[cfg(test)]
mod tests {
	use std::io;

	use reqwest::dns::{Name, Resolve, Resolving};

	use super::*;

	const SECRET_URL: &str = "https://example.invalid/path?key=fixture-secret";

	struct FailingResolver;

	impl Resolve for FailingResolver {
		fn resolve(&self, _: Name) -> Resolving {
			Box::pin(async { Err(io::Error::other(SECRET_URL).into()) })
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

	fn assert_safe_chain(error: &Error) {
		let cause = error.source().expect("sanitized typed cause");
		assert!(cause.is::<Cause>());
		assert!(cause.source().is_none());
		let rendered = format!("{error} {error:?} {cause} {cause:?}");
		assert!(!rendered.contains(SECRET_URL));
		assert!(!rendered.contains("fixture-secret"));
		assert!(!error.to_string().contains(&cause.to_string()));
	}
}
