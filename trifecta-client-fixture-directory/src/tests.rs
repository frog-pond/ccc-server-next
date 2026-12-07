use core::{
	future::Future,
	pin::pin,
	task::{Context, Poll, Waker},
};

use super::*;

const FIXTURE: &str = "generated/carleton-sumo.json";

fn directory() -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/ccc-server")
}

fn complete<F: Future>(future: F) -> F::Output {
	let mut future = pin!(future);
	match future
		.as_mut()
		.poll(&mut Context::from_waker(Waker::noop()))
	{
		Poll::Ready(result) => result,
		Poll::Pending => panic!("fixture reads finish synchronously"),
	}
}

#[test]
#[expect(
	clippy::cognitive_complexity,
	reason = "Check the diagnostic and logged URI from the same rejected request"
)]
fn fixture_lookup_and_request_log_keep_the_query() {
	let uri = Uri::from_static("https://example.invalid/fixture?secret=unlisted");
	let registered = Uri::from_static("https://example.invalid/fixture?version=1");
	let client = FixtureDirectoryClient::new(directory(), [(registered, FIXTURE.into())])
		.expect("fixture client");
	let request = Request::get(uri.clone()).body(()).expect("request");

	let error = complete(client.send(request)).expect_err("query did not match");
	assert!(matches!(error, Error::UnlistedUrl(_)));
	assert_eq!(
		error.to_string(),
		"no fixture for https://example.invalid/fixture"
	);
	assert!(!format!("{error:?}").contains("unlisted"));
	assert_eq!(
		client
			.requests()
			.iter()
			.map(Request::uri)
			.collect::<Vec<_>>(),
		[&uri]
	);
}

#[test]
fn rejects_and_records_non_get_requests() {
	let uri = Uri::from_static("https://example.invalid/fixture");
	let client = FixtureDirectoryClient::new(directory(), []).expect("fixture client");
	let request = Request::post(uri).body(()).expect("request");

	assert!(matches!(
		complete(client.send(request)),
		Err(Error::Method(Method::POST))
	));
	assert_eq!(
		client
			.requests()
			.iter()
			.map(Request::method)
			.collect::<Vec<_>>(),
		[&Method::POST]
	);
}

#[test]
fn fixture_paths_require_a_relative_file_without_parent_components() {
	let directory = directory();
	let uri = Uri::from_static("https://example.invalid/fixture");
	for path in [
		PathBuf::new(),
		".".into(),
		directory.join(FIXTURE),
		"../outside".into(),
		"generated/../outside".into(),
	] {
		let result = FixtureDirectoryClient::new(directory.clone(), [(uri.clone(), path.clone())]);
		assert_eq!(
			result.expect_err("invalid path rejected"),
			BuildError::InvalidPath(path)
		);
	}
	assert!(
		FixtureDirectoryClient::new(directory, [(uri, PathBuf::from("./").join(FIXTURE))]).is_ok()
	);
}

#[test]
fn missing_fixture_reports_read_error() {
	let uri = Uri::from_static("https://example.invalid/missing");
	let directory = directory();
	let relative = PathBuf::from("nonexistent-fixture-directory/missing");
	let client = FixtureDirectoryClient::new(directory.clone(), [(uri.clone(), relative.clone())])
		.expect("valid relative path");
	let request = Request::get(uri).body(()).expect("request");

	let error = complete(client.send(request)).expect_err("fixture file is missing");
	assert!(matches!(error, Error::Read { path, source }
		if path == directory.join(relative) && source.kind() == io::ErrorKind::NotFound));
}

#[test]
fn duplicate_full_uri_is_rejected_without_exposing_its_query() {
	let uri = Uri::from_static("https://example.invalid/fixture?secret=duplicate");
	let duplicate = [
		(uri.clone(), FIXTURE.into()),
		(uri.clone(), "second.json".into()),
	];
	let error = FixtureDirectoryClient::new(directory(), duplicate).expect_err("duplicate URI");
	assert_eq!(error, BuildError::DuplicateUrl(RequestedUrl::from(&uri)));
	assert_eq!(
		error.to_string(),
		"duplicate fixture URL https://example.invalid/fixture"
	);
	assert!(!format!("{error:?}").contains("secret"));
}
