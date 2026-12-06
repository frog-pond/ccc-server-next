//! Native HTTP transport for Trifecta sources.
//!
//! A native entry point builds a [`ReqwestClient`] and supplies it to a
//! pipeline. The client sends requests through reqwest and returns buffered
//! HTTP responses for the source to interpret.

#![cfg(not(target_arch = "wasm32"))]

use core::{error::Error as StdError, fmt};

use bytes::Bytes;
use http::{Request, Response};
use reqwest::{redirect::Policy, ClientBuilder};
use trifecta_client::Client;

/// Sends requests with a reqwest client whose redirect policy is disabled.
#[allow(dead_code, reason = "Field for the types review draft")]
pub struct ReqwestClient {
	client: reqwest::Client,
}

impl ReqwestClient {
	/// Builds the transport from the entry point's settings with redirects off.
	///
	/// The redirect policy is set here, overriding any policy in the builder.
	///
	/// # Errors
	///
	/// Returns [`Error::Send`] if reqwest cannot initialize the client.
	pub fn new(builder: ClientBuilder) -> Result<Self, Error> {
		let client = builder
			.redirect(Policy::none())
			.build()
			.map_err(|error| Error::Send(Cause::new(error)))?;
		Ok(Self { client })
	}
}

impl Client for ReqwestClient {
	type Request = Request<()>;
	type Response = Response<Bytes>;
	type Error = Error;

	#[expect(
		clippy::todo,
		unused_variables,
		reason = "Signature for types review, rubric E3"
	)]
	async fn send(&self, request: Request<()>) -> Result<Response<Bytes>, Error> {
		todo!()
	}
}

/// Why reqwest could not deliver a complete HTTP response.
///
/// Every HTTP status is returned to the caller if the response can be read.
#[derive(Debug)]
pub enum Error {
	/// Reqwest could not initialize the client, prepare the request, or send it.
	Send(Cause),
	/// A response was received, but reqwest could not read its complete body.
	ReadBody(Cause),
}

/// A reqwest error with its request URL removed before it can be reported.
#[derive(Debug)]
pub struct Cause(reqwest::Error);

impl Cause {
	fn new(error: reqwest::Error) -> Self {
		Self(error.without_url())
	}
}

impl fmt::Display for Error {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Send(cause) => write!(formatter, "HTTP send failed: {}", cause.0),
			Self::ReadBody(cause) => write!(formatter, "HTTP body read failed: {}", cause.0),
		}
	}
}

impl StdError for Error {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		match self {
			Self::Send(cause) | Self::ReadBody(cause) => Some(&cause.0),
		}
	}
}

#[cfg(test)]
mod tests {
	use http::StatusCode;
	use reqwest::{ResponseBuilderExt, Url};

	use super::*;

	#[test]
	fn transport_errors_strip_urls_from_formatting_and_cause() {
		assert_url_redacted(Error::Send);
		assert_url_redacted(Error::ReadBody);
	}

	fn assert_url_redacted(wrap: impl FnOnce(Cause) -> Error) {
		let url = Url::parse("https://example.invalid/test?key=fixture-secret").expect("valid URL");
		let response: reqwest::Response = Response::builder()
			.status(StatusCode::BAD_GATEWAY)
			.url(url.clone())
			.body(Bytes::new())
			.expect("valid synthetic response")
			.into();
		let raw_error = response
			.error_for_status()
			.expect_err("synthetic HTTP error");
		assert_eq!(raw_error.url(), Some(&url));

		let error = wrap(Cause::new(raw_error));
		let cause = error
			.source()
			.and_then(|source| source.downcast_ref::<reqwest::Error>())
			.expect("original typed cause");
		assert_eq!(cause.url(), None);
		let rendered = format!("{error} {error:?} {cause} {cause:?}");
		assert!(!rendered.contains(url.as_str()));
		assert!(!rendered.contains("fixture-secret"));
	}
}
