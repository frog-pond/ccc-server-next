//! Runs the same source and transform against all three HTTP clients.

#![cfg(not(target_arch = "wasm32"))]
#![expect(
	clippy::expect_used,
	reason = "Native integration-test helpers assert setup and protocol success at the failing step"
)]

use std::{
	convert::Infallible,
	error::Error,
	fmt,
	path::{Path, PathBuf},
	sync::Arc,
	time::Duration,
};

use bytes::Bytes;
use http::{Request, Response, StatusCode, Uri};
use tokio::{
	io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
	net::TcpListener,
	time::timeout,
};
use trifecta::{
	operation::{Operation, Outcome},
	source::{Fetched, Source},
	transform::Transform,
	uncached::Pipeline,
};
use trifecta_client::Client;
use trifecta_client_fixture_directory::{
	BuildError as FixtureBuildError, Error as FixtureError, FixtureDirectoryClient,
};
use trifecta_client_http_reqwest::{Error as HttpError, ReqwestClient};

const FIXTURE: &str = "generated/carleton-sumo.json";
const BODY: &[u8] = include_bytes!("../../fixtures/ccc-server/generated/carleton-sumo.json");

#[derive(Debug)]
enum FetchError<E> {
	Request(http::Error),
	Client(E),
	Status(StatusCode),
}

impl<E: Error> fmt::Display for FetchError<E> {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Request(error) => error.fmt(formatter),
			Self::Client(error) => fmt::Display::fmt(error, formatter),
			Self::Status(status) => write!(formatter, "unexpected {status}"),
		}
	}
}

impl<E: Error + 'static> Error for FetchError<E> {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		match self {
			Self::Request(error) => Some(error),
			Self::Client(error) => Some(error),
			Self::Status(_) => None,
		}
	}
}

struct Feed;

impl<C> Source<Uri, C> for Feed
where
	C: Client<Request = Request<()>, Response = Response<Bytes>>,
	C::Error: 'static,
{
	type Response = Bytes;
	type Error = FetchError<C::Error>;

	async fn fetch(&self, client: &C, url: &Uri) -> Result<Fetched<Bytes, Self::Error>, Self::Error> {
		let request = Request::get(url.clone())
			.body(())
			.map_err(FetchError::Request)?;
		let response = client.send(request).await.map_err(FetchError::Client)?;
		if !response.status().is_success() {
			return Err(FetchError::Status(response.status()));
		}
		Ok(Fetched::new(response.into_body()))
	}
}

struct Length;

impl Transform<Uri, Bytes, usize> for Length {
	type Error = Infallible;

	fn transform(&self, _: &Uri, response: &Bytes) -> Result<usize, Infallible> {
		Ok(response.len())
	}
}

impl<E> From<Infallible> for FetchError<E> {
	fn from(error: Infallible) -> Self {
		match error {}
	}
}

struct Memory;

impl Client for Memory {
	type Request = Request<()>;
	type Response = Response<Bytes>;
	type Error = Infallible;

	async fn send(&self, _: Request<()>) -> Result<Self::Response, Infallible> {
		Ok(Response::new(Bytes::from_static(BODY)))
	}
}

fn operation<C>(client: C) -> Operation<Uri, usize, FetchError<C::Error>>
where
	C: Client<Request = Request<()>, Response = Response<Bytes>> + 'static,
	C::Error: Send + Sync + 'static,
{
	Pipeline::new(client, Feed, Length).into_operation()
}

fn length<E: Error>(
	outcome: Result<Outcome<usize, FetchError<E>>, trifecta::operation::Error<FetchError<E>>>,
) -> usize {
	*outcome.expect("successful pipeline").value()
}

async fn serve_one(listener: TcpListener, status: &str, headers: &str, body: &[u8]) {
	let head = format!(
		"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
		body.len()
	);
	serve_response(listener, head.as_bytes(), body).await;
}

async fn serve_response(listener: TcpListener, head: &[u8], body: &[u8]) {
	let (stream, _) = listener.accept().await.expect("loopback client");
	let mut stream = BufReader::new(stream);
	let mut line = String::new();
	loop {
		line.clear();
		let count = stream.read_line(&mut line).await.expect("request headers");
		assert_ne!(count, 0, "request ended before blank line");
		if line == "\r\n" {
			break;
		}
	}
	stream
		.get_mut()
		.write_all(head)
		.await
		.expect("response headers");
	stream
		.get_mut()
		.write_all(body)
		.await
		.expect("response body");
}

#[tokio::test]
async fn one_pipeline_works_with_memory_directory_and_reqwest() {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("loopback socket");
	let url: Uri = format!(
		"http://{}/fixture?version=1",
		listener.local_addr().expect("bound socket")
	)
	.parse()
	.expect("loopback URL");
	let directory = fixture_directory();
	let fixture = FixtureDirectoryClient::new(directory, [(url.clone(), PathBuf::from(FIXTURE))])
		.expect("fixture client");
	let fixture = Arc::new(fixture);
	let client = ReqwestClient::new(reqwest::Client::builder(), []).expect("native client");
	let native = operation(client.clone());

	assert_eq!(
		length(operation(Memory).perform(url.clone()).await),
		BODY.len()
	);
	assert_eq!(
		length(operation(Arc::clone(&fixture)).perform(url.clone()).await),
		BODY.len()
	);
	let requests = fixture.requests();
	assert_eq!(
		requests.iter().map(Request::uri).collect::<Vec<_>>(),
		[&url]
	);
	let (outcome, ()) = timeout(Duration::from_secs(10), async {
		tokio::join!(native.perform(url), serve_one(listener, "200 OK", "", BODY))
	})
	.await
	.expect("loopback exchange completes");
	assert_eq!(length(outcome), BODY.len());
}

async fn native_reply(status: &str, headers: &str) -> Response<Bytes> {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("loopback socket");
	let url = format!("http://{}/", listener.local_addr().expect("bound socket"));
	let retry = reqwest::retry::for_host("127.0.0.1")
		.no_budget()
		.classify_fn(|exchange| {
			if exchange.status() == Some(StatusCode::SERVICE_UNAVAILABLE) {
				exchange.retryable()
			} else {
				exchange.success()
			}
		});
	let builder = reqwest::Client::builder()
		.retry(retry)
		.redirect(reqwest::redirect::Policy::limited(5));
	let client = ReqwestClient::new(builder, []).expect("native client");
	let request = Request::get(url).body(()).expect("request");
	let (reply, ()) = timeout(Duration::from_secs(10), async {
		tokio::join!(
			client.send(request),
			serve_one(listener, status, headers, b"test body")
		)
	})
	.await
	.expect("loopback exchange completes");
	reply.expect("returns original HTTP response")
}

#[tokio::test]
async fn keeps_503_and_retry_after_without_retrying() {
	let reply = native_reply("503 Service Unavailable", "Retry-After: 37\r\n").await;
	assert_eq!(reply.status(), StatusCode::SERVICE_UNAVAILABLE);
	assert_eq!(
		reply.headers().get("retry-after").expect("Retry-After"),
		"37"
	);
	assert_eq!(reply.body().as_ref(), b"test body");
}

#[tokio::test]
async fn returns_a_redirect_without_following_it() {
	let reply = native_reply("302 Found", "Location: /same-host\r\n").await;
	assert_eq!(reply.status(), StatusCode::FOUND);
	assert_eq!(
		reply.headers().get("location").expect("Location"),
		"/same-host"
	);
}

#[tokio::test]
async fn fixture_lookup_and_request_log_keep_the_query() {
	let uri: Uri = "https://example.invalid/fixture?secret=unlisted"
		.parse()
		.expect("URI");
	let registered: Uri = "https://example.invalid/fixture?version=1"
		.parse()
		.expect("URI");
	let directory = fixture_directory();
	let client = FixtureDirectoryClient::new(directory, [(registered, PathBuf::from(FIXTURE))])
		.expect("fixture client");
	let get = Request::get(uri.clone()).body(()).expect("request");
	let error = client.send(get).await.expect_err("query did not match");
	assert!(matches!(error, FixtureError::UnlistedUrl(_)));
	assert_eq!(
		error.to_string(),
		"no fixture for https://example.invalid/fixture"
	);
	assert!(!format!("{error:?}").contains("unlisted"));

	let post = Request::post(uri.clone()).body(()).expect("request");
	let error = client.send(post).await.expect_err("method rejected");
	assert!(matches!(error, FixtureError::Method(http::Method::POST)));
	let requests = client.requests();
	assert_eq!(
		requests.iter().map(Request::uri).collect::<Vec<_>>(),
		[&uri, &uri]
	);
}

fn fixture_directory() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/ccc-server")
}

#[test]
fn fixture_paths_require_a_relative_file_without_parent_components() {
	let directory = fixture_directory();
	let uri = Uri::from_static("https://example.invalid/fixture");
	for path in [
		PathBuf::new(),
		PathBuf::from("."),
		directory.join(FIXTURE),
		PathBuf::from("../outside"),
		PathBuf::from("generated/../outside"),
	] {
		let result = FixtureDirectoryClient::new(directory.clone(), [(uri.clone(), path.clone())]);
		assert!(matches!(result, Err(FixtureBuildError::InvalidPath(invalid)) if invalid == path));
	}
	assert!(
		FixtureDirectoryClient::new(directory, [(uri, PathBuf::from("./").join(FIXTURE))]).is_ok()
	);
}

#[tokio::test]
async fn missing_fixture_reports_read_error() {
	let uri = Uri::from_static("https://example.invalid/missing");
	let directory = fixture_directory();
	let relative = PathBuf::from("nonexistent-fixture-directory/missing");
	let client = FixtureDirectoryClient::new(directory.clone(), [(uri.clone(), relative.clone())])
		.expect("a valid relative path");
	let request = Request::get(uri).body(()).expect("request");
	let error = client
		.send(request)
		.await
		.expect_err("fixture file is missing");
	assert!(matches!(error, FixtureError::Read { path, source }
		if path == directory.join(relative) && source.kind() == std::io::ErrorKind::NotFound));
}

#[tokio::test]
async fn truncated_http_response_is_a_body_read_error() {
	let listener = TcpListener::bind("127.0.0.1:0")
		.await
		.expect("loopback socket");
	let request = Request::get(format!(
		"http://{}/",
		listener.local_addr().expect("bound socket")
	))
	.body(())
	.expect("request");
	let client = ReqwestClient::new(reqwest::Client::builder(), []).expect("native client");
	let (outcome, ()) = timeout(Duration::from_secs(10), async {
		tokio::join!(
			client.send(request),
			serve_response(
				listener,
				b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n",
				b"short"
			),
		)
	})
	.await
	.expect("loopback exchange completes");
	assert!(matches!(outcome, Err(HttpError::ReadBody(_))));
}
