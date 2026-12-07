//! A test transport that serves recorded responses from a fixture directory.
//!
//! Native tests supply a directory and its URL table to
//! `FixtureDirectoryClient`. A source sends normal HTTP requests and the
//! client reads the corresponding fixture and records the request.

#![cfg(not(target_arch = "wasm32"))]

use core::{
	error::Error as StdError,
	fmt,
	future::{ready, Future},
};
use std::{
	collections::HashMap,
	fs, io,
	path::{Component, Path, PathBuf},
	sync::{Mutex, MutexGuard, PoisonError},
};

use bytes::Bytes;
use http::{uri::Scheme, Method, Request, Response, Uri};
use trifecta_client::Client;

/// Serves HTTP GETs with a 200 response backed by the file for the full URI.
///
/// File reads block and are intended for native tests. The directory and its
/// contents, including symbolic links, must be trusted test data. Sending a
/// request reads the file before returning the ready future.
pub struct FixtureDirectoryClient {
	directory: PathBuf,
	fixtures: HashMap<Uri, PathBuf>,
	requests: Mutex<Vec<Request<()>>>,
}

impl fmt::Debug for FixtureDirectoryClient {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("FixtureDirectoryClient")
			.finish_non_exhaustive()
	}
}

impl FixtureDirectoryClient {
	/// Sets up the fixture lookup table and an empty request log.
	///
	/// Each full URI must occur at most once.
	///
	/// # Errors
	///
	/// Returns [`BuildError::InvalidPath`] if a path has no filename, is rooted or
	/// prefixed, or contains a parent component. Returns [`BuildError::DuplicateUrl`]
	/// if the table contains the same full URI twice.
	pub fn new(
		directory: PathBuf,
		fixtures: impl IntoIterator<Item = (Uri, PathBuf)>,
	) -> Result<Self, BuildError> {
		let mut table = HashMap::new();
		for (url, path) in fixtures {
			if !valid_fixture_path(&path) {
				return Err(BuildError::InvalidPath(path));
			}
			match table.entry(url) {
				std::collections::hash_map::Entry::Vacant(entry) => {
					entry.insert(path);
				}
				std::collections::hash_map::Entry::Occupied(entry) => {
					return Err(BuildError::DuplicateUrl(RequestedUrl::from(entry.key())));
				}
			}
		}
		Ok(Self {
			directory,
			fixtures: table,
			requests: Mutex::new(Vec::new()),
		})
	}

	/// Returns a snapshot of the original requests, including rejected requests.
	pub fn requests(&self) -> Vec<Request<()>> {
		self.request_log().clone()
	}

	fn serve(&self, request: Request<()>) -> Result<Response<Bytes>, Error> {
		let fixture = self.fixture(&request);
		self.request_log().push(request);
		let path = self.directory.join(fixture?);
		let bytes = fs::read(&path).map_err(|source| Error::Read { path, source })?;
		Ok(Response::new(Bytes::from(bytes)))
	}

	fn fixture(&self, request: &Request<()>) -> Result<&PathBuf, Error> {
		if request.method() != Method::GET {
			return Err(Error::Method(request.method().clone()));
		}
		self
			.fixtures
			.get(request.uri())
			.ok_or_else(|| Error::UnlistedUrl(RequestedUrl::from(request.uri())))
	}

	fn request_log(&self) -> MutexGuard<'_, Vec<Request<()>>> {
		// A snapshot or append leaves the Vec usable even if a holder panics.
		self.requests.lock().unwrap_or_else(PoisonError::into_inner)
	}
}

fn valid_fixture_path(path: &Path) -> bool {
	path.file_name().is_some()
		&& path
			.components()
			.all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

impl Client for FixtureDirectoryClient {
	type Request = Request<()>;
	type Response = Response<Bytes>;
	type Error = Error;

	fn send(
		&self,
		request: Request<()>,
	) -> impl Future<Output = Result<Response<Bytes>, Error>> + Send {
		ready(self.serve(request))
	}
}

/// A request URL reduced to its scheme, host, and path for error reporting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestedUrl {
	scheme: Option<Scheme>,
	host: Option<String>,
	path: String,
}

impl From<&Uri> for RequestedUrl {
	fn from(uri: &Uri) -> Self {
		Self {
			scheme: uri.scheme().cloned(),
			host: uri.host().map(str::to_owned),
			path: uri.path().to_owned(),
		}
	}
}

impl fmt::Display for RequestedUrl {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		if let Some(scheme) = &self.scheme {
			write!(formatter, "{scheme}://")?;
		}
		if let Some(host) = &self.host {
			formatter.write_str(host)?;
		}
		formatter.write_str(&self.path)
	}
}

/// Why a fixture directory client could not be configured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
	/// The supplied path is invalid for a fixture relative to the directory.
	InvalidPath(PathBuf),
	/// A full URI occurs more than once. The diagnostic omits its query.
	DuplicateUrl(RequestedUrl),
}

impl fmt::Display for BuildError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::InvalidPath(path) => write!(formatter, "invalid fixture path {}", path.display()),
			Self::DuplicateUrl(url) => write!(formatter, "duplicate fixture URL {url}"),
		}
	}
}

impl StdError for BuildError {}

/// Why a fixture directory could not serve a request.
#[derive(Debug)]
pub enum Error {
	/// A request used a method other than GET.
	Method(Method),
	/// The request URI has no table entry. The reported URL excludes its query.
	UnlistedUrl(RequestedUrl),
	/// Reading the selected fixture failed.
	Read {
		/// The file the client tried to read.
		path: PathBuf,
		/// The filesystem error returned by the read.
		source: io::Error,
	},
}

impl fmt::Display for Error {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Method(method) => write!(formatter, "fixture client does not serve {method}"),
			Self::UnlistedUrl(url) => write!(formatter, "no fixture for {url}"),
			Self::Read { path, .. } => write!(formatter, "failed to read fixture {}", path.display()),
		}
	}
}

impl StdError for Error {
	fn source(&self) -> Option<&(dyn StdError + 'static)> {
		match self {
			Self::Read { source, .. } => Some(source),
			_ => None,
		}
	}
}

#[cfg(test)]
mod tests;
