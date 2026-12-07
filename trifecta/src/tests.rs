use std::{
	convert::Infallible,
	error::Error as StdError,
	fmt,
	future::Future,
	sync::{
		atomic::{AtomicUsize, Ordering},
		Arc,
	},
	task::{Context, Poll, Waker},
};

use trifecta_client::{Client, MaybeSend};
use wasm_bindgen_test::wasm_bindgen_test;

use crate::{
	operation::{CacheStatus, Error, Failure, Operation, ToleratedFailure},
	pipeline::Selector,
	source::{Failed, Fetched, Source},
	transform::Transform,
	uncached::Pipeline,
};

#[derive(Debug, PartialEq, Eq)]
enum StageError {
	Source,
	Optional,
	Transform,
}

impl fmt::Display for StageError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{self:?}")
	}
}

impl StdError for StageError {}

struct NoTransport;

impl Client for NoTransport {
	type Request = ();
	type Response = ();
	type Error = Infallible;

	fn send(&self, (): ()) -> impl Future<Output = Result<(), Infallible>> + MaybeSend {
		core::future::ready(Ok(()))
	}
}

#[derive(Clone, Default)]
struct Calls {
	fetch: Arc<AtomicUsize>,
	transform: Arc<AtomicUsize>,
}

enum FetchResult {
	Success,
	WithToleratedFailure,
	Failed,
	FailedAfterToleratingFailure,
}

struct TestSource {
	calls: Calls,
	result: FetchResult,
}

impl Source<u8, NoTransport> for TestSource {
	type Response = u8;
	type Error = StageError;

	fn fetch(
		&self,
		_: &NoTransport,
		request: &u8,
	) -> impl Future<Output = Result<Fetched<u8, StageError>, Failed<StageError>>> + MaybeSend {
		self.calls.fetch.fetch_add(1, Ordering::Relaxed);
		core::future::ready(match self.result {
			FetchResult::Success => Ok(Fetched::new(*request)),
			FetchResult::WithToleratedFailure => Ok(Fetched {
				response: *request,
				tolerated: vec![StageError::Optional],
			}),
			FetchResult::Failed => Err(Failed::new(StageError::Source)),
			FetchResult::FailedAfterToleratingFailure => Err(Failed {
				cause: StageError::Source,
				tolerated: vec![StageError::Optional],
			}),
		})
	}
}

struct TestTransform {
	calls: Calls,
}

impl Transform<u8, u8, u16> for TestTransform {
	type Error = StageError;

	fn transform(&self, request: &u8, response: &u8) -> Result<u16, StageError> {
		self.calls.transform.fetch_add(1, Ordering::Relaxed);
		if *request == 0 {
			return Err(StageError::Transform);
		}
		Ok(u16::from(*response) * 2)
	}
}

fn operation(result: FetchResult, calls: &Calls) -> Operation<u8, u16, StageError> {
	Pipeline::new(
		NoTransport,
		TestSource {
			calls: calls.clone(),
			result,
		},
		TestTransform {
			calls: calls.clone(),
		},
	)
	.into_operation()
}

fn complete<F: Future + MaybeSend>(future: F) -> F::Output {
	let mut future = std::pin::pin!(future);
	let mut context = Context::from_waker(Waker::noop());
	match future.as_mut().poll(&mut context) {
		Poll::Ready(result) => result,
		Poll::Pending => panic!("test pipeline performs no I/O"),
	}
}

#[wasm_bindgen_test(unsupported = test)]
#[expect(
	clippy::cognitive_complexity,
	reason = "Both invocations share counters so the test detects extra stage calls across entry points"
)]
fn perform_and_bypass_futures_are_maybe_send_and_run_each_stage_once() {
	let calls = Calls::default();
	let operation = operation(FetchResult::Success, &calls);
	let outcome = complete(operation.perform(3)).expect("normal outcome");
	assert_eq!(outcome.value(), &6);
	assert_eq!(outcome.observations().cache_status(), CacheStatus::Disabled);
	assert_eq!(calls.fetch.load(Ordering::Relaxed), 1);
	assert_eq!(calls.transform.load(Ordering::Relaxed), 1);

	let outcome = complete(operation.perform_bypassing_cache(4)).expect("bypass outcome");
	assert_eq!(outcome.value(), &8);
	assert_eq!(outcome.observations().cache_status(), CacheStatus::Bypassed);
	assert_eq!(calls.fetch.load(Ordering::Relaxed), 2);
	assert_eq!(calls.transform.load(Ordering::Relaxed), 2);
}

#[wasm_bindgen_test(unsupported = test)]
fn reports_optional_source_failure_with_the_value() {
	let operation = operation(FetchResult::WithToleratedFailure, &Calls::default());
	let outcome = complete(operation.perform(3)).expect("optional error is tolerated");
	let (value, observations, tolerated) = outcome.map(|value| value + 1).into_parts();

	assert_eq!(value, 7);
	assert_eq!(observations.cache_status(), CacheStatus::Disabled);
	assert!(matches!(
		tolerated.as_slice(),
		[ToleratedFailure::Source(StageError::Optional)]
	));
}

#[wasm_bindgen_test(unsupported = test)]
#[expect(
	clippy::cognitive_complexity,
	reason = "Check the error and both stage counters for the same failed invocation"
)]
fn source_failure_prevents_transform() {
	let calls = Calls::default();
	let error =
		complete(operation(FetchResult::Failed, &calls).perform(3)).expect_err("source fails");
	assert_eq!(error.failure, Failure::Source(StageError::Source));
	assert_eq!(error.tolerated, []);
	assert_eq!(
		error.source().and_then(|cause| cause.downcast_ref()),
		Some(&StageError::Source)
	);
	assert_eq!(calls.fetch.load(Ordering::Relaxed), 1);
	assert_eq!(calls.transform.load(Ordering::Relaxed), 0);
}

#[wasm_bindgen_test(unsupported = test)]
fn source_failure_preserves_earlier_tolerated_failures() {
	let calls = Calls::default();
	let operation = operation(FetchResult::FailedAfterToleratingFailure, &calls);
	let error = complete(operation.perform_bypassing_cache(3)).expect_err("source fails");
	assert_eq!(
		error,
		Error {
			failure: Failure::Source(StageError::Source),
			tolerated: vec![ToleratedFailure::Source(StageError::Optional)],
		}
	);
	assert_eq!(calls.transform.load(Ordering::Relaxed), 0);
}

#[wasm_bindgen_test(unsupported = test)]
fn transform_failure_preserves_its_cause_and_tolerated_source_failures() {
	let calls = Calls::default();
	let error = complete(operation(FetchResult::WithToleratedFailure, &calls).perform(0))
		.expect_err("transform fails");
	assert_eq!(
		error,
		Error {
			failure: Failure::Transformation(StageError::Transform),
			tolerated: vec![ToleratedFailure::Source(StageError::Optional)],
		}
	);
	assert_eq!(
		error.source().and_then(|cause| cause.downcast_ref()),
		Some(&StageError::Transform)
	);
	assert_eq!(calls.fetch.load(Ordering::Relaxed), 1);
	assert_eq!(calls.transform.load(Ordering::Relaxed), 1);
}

struct Pick {
	even: Operation<u8, u16, StageError>,
	odd: Operation<u8, u16, StageError>,
}

impl Selector<u8, u16, StageError> for Pick {
	fn select(&self, request: &u8) -> &Operation<u8, u16, StageError> {
		if request.is_multiple_of(2) {
			&self.even
		} else {
			&self.odd
		}
	}
}

#[wasm_bindgen_test(unsupported = test)]
#[expect(
	clippy::cognitive_complexity,
	reason = "Keep both selected operations in one test of the cloned selector"
)]
fn cloned_selector_dispatches_both_entry_points() {
	let even_calls = Calls::default();
	let odd_calls = Calls::default();
	let operation = Operation::from_selector(Pick {
		even: operation(FetchResult::Success, &even_calls),
		odd: operation(FetchResult::WithToleratedFailure, &odd_calls),
	});
	let clone = operation.clone();
	let even = complete(clone.perform(2)).expect("even choice");
	let odd = complete(operation.perform_bypassing_cache(3)).expect("odd choice");
	assert_eq!(even.value(), &4);
	assert_eq!(even.tolerated_failures(), []);
	assert_eq!(odd.value(), &6);
	assert_eq!(odd.observations().cache_status(), CacheStatus::Bypassed);
	assert!(matches!(
		odd.tolerated_failures(),
		[ToleratedFailure::Source(StageError::Optional)]
	));
	assert_eq!(even_calls.fetch.load(Ordering::Relaxed), 1);
	assert_eq!(odd_calls.fetch.load(Ordering::Relaxed), 1);
}
