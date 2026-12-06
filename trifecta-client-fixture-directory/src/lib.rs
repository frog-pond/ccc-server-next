//! A test transport that serves recorded responses from a fixture directory.
//!
//! Native tests supply a directory and its URL table to
//! `FixtureDirectoryClient`. A source sends normal HTTP requests and the
//! client reads the corresponding fixture and records the request.

#![cfg(not(target_arch = "wasm32"))]

use core::{error::Error as StdError, fmt};
use std::{collections::HashMap, io, path::PathBuf, sync::Mutex};

use bytes::Bytes;
use http::{Request, Response, Uri};
use trifecta_client::Client;

/// Returns HTTP 200 responses backed by files selected by the request URI.
///
/// File reads block and are intended for native tests. The directory and its
/// contents, including symbolic links, must be trusted test data.
#[allow(dead_code, reason = "Fields for the types review draft")]
pub struct FixtureDirectoryClient {
	directory: PathBuf,
	fixtures: HashMap<Uri, PathBuf>,
	requests: Mutex<Vec<Request<()>>>,
}

impl FixtureDirectoryClient {
	/// Sets up the fixture lookup table and an empty request log.
	///
	/// The last entry for a URI is used if it appears more than once.
	///
	/// # Errors
	///
	/// Returns [`Error::InvalidPath`] if a fixture path is empty, absolute,
	/// or contains a parent component.
	#[expect(
		clippy::todo,
		unused_variables,
		reason = "Signature for types review, rubric E3"
	)]
	pub fn new(
		directory: PathBuf,
		fixtures: impl IntoIterator<Item = (Uri, PathBuf)>,
	) -> Result<Self, Error> {
		todo!()
	}

	/// Returns a snapshot of requests received, including unsuccessful lookups.
	#[expect(clippy::todo, reason = "Signature for types review, rubric E3")]
	pub fn requests(&self) -> Vec<Request<()>> {
		todo!()
	}
}

impl Client for FixtureDirectoryClient {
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

/// Why a fixture directory could not be configured or serve a request.
#[derive(Debug)]
pub enum Error {
	/// The supplied fixture path is empty, absolute, or contains a parent component.
	InvalidPath(PathBuf),
	/// The request URI has no entry in the fixture table.
	UnlistedUrl(Uri),
	/// Reading the selected fixture failed.
	Read {
		/// The file the client tried to read.
		path: PathBuf,
		/// The filesystem error returned by the read.
		source: io::Error,
	},
}

#[expect(
	clippy::todo,
	unused_variables,
	reason = "Signature for types review, rubric E3"
)]
impl fmt::Display for Error {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		todo!()
	}
}

#[expect(clippy::todo, reason = "Signature for types review, rubric E3")]
impl StdError for Error {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		todo!()
	}
}
