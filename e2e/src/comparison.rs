//! Route inventory inputs and the pair of requests built from each example.

use std::collections::BTreeMap;

use reqwest::{header::HeaderMap, StatusCode, Url};
use serde::Deserialize;

/// The GET cases are selected from the pinned Worker inventory in
/// `docs/reference/routes.toml`.
#[derive(Deserialize)]
struct Inventory {
	/// Every `[[route]]` row, including the webhook and host-level routes.
	#[serde(rename = "route")]
	routes: Vec<InventoryRoute>,
}

/// The namespace that owns a row in the reference route inventory.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
enum Scope {
	/// A route outside either campus prefix, such as the legacy host's ping.
	#[serde(rename = "")]
	Host,
	/// Routes below `/edu.stolaf/` and aliases on its legacy hosts.
	#[serde(rename = "edu.stolaf")]
	StOlaf,
	/// Routes below `/edu.carleton/` and aliases on its legacy hosts.
	#[serde(rename = "edu.carleton")]
	Carleton,
}

/// The methods listed by the Worker inventory. POST is the Sentry webhook,
/// which the comparison runner never calls.
#[derive(PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum InventoryMethod {
	/// Eligible for comparison.
	Get,
	/// Excluded from the plan to avoid writing to an upstream service.
	Post,
}

/// One inventory row. Fields unrelated to sending and comparing requests are
/// ignored when decoding the TOML.
#[derive(Deserialize)]
struct InventoryRoute {
	/// Stable inventory identifier used to locate the route behind a diff.
	id: String,
	/// Campus namespace or the host-level inventory scope.
	campus: Scope,
	/// Worker path below the campus mount, possibly with named path segments.
	path: String,
	/// Methods the Worker advertises. The runner sends GET requests only.
	methods: Vec<InventoryMethod>,
	/// Canonical legacy paths with their leading `/v1` segment.
	legacy: Vec<String>,
	/// Documented query parameter names for validating example inputs.
	query: Vec<String>,
	/// Explicit request inputs. With no examples, only a path without
	/// substitutions gets an implicit request with an empty query.
	#[serde(default)]
	examples: Vec<RequestExample>,
	/// Top-level JSON fields whose values describe cache state or refresh time.
	/// Their presence is still compared.
	#[serde(default)]
	volatile_json_fields: Vec<String>,
	/// Whether the Worker sometimes sets max-age from the seconds remaining
	/// until local midnight.
	#[serde(default)]
	max_age_counts_down: bool,
}

/// One set of path substitutions and query values from an inventory row.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestExample {
	/// One replacement per `:name` segment. The planner encodes each value
	/// as a single URL path segment.
	#[serde(default)]
	path: BTreeMap<String, String>,
	/// Explicit query values. An empty map exercises the default response.
	#[serde(default)]
	query: BTreeMap<String, String>,
}

/// A validated HTTP or HTTPS base URL with a directory path and no query or
/// fragment. The final path segment determines which inventory spelling to use.
enum BaseAddress {
	/// A URL ending in the selected campus, or an origin for host routes.
	Worker(Url),
	/// A campus-specific URL ending in `/v1/`, with or without a campus prefix.
	Legacy(Url),
}

/// Invalid input reported before making any comparison requests.
enum PlanError {
	/// The embedded reference inventory could not be decoded.
	Inventory(toml::de::Error),
	/// A supplied base address was not a URL.
	Url(url::ParseError),
	/// A base's scheme, path, or URL components are unsupported for the scope.
	InvalidBase(Url),
	/// An inventory example did not supply a value for this path parameter.
	MissingPathParameter { route: String, name: String },
	/// An example supplied a path or query parameter absent from the inventory.
	UnknownParameter { route: String, name: String },
	/// No comparable GET requests were found for the supplied route selection.
	NoMatchingRoutes,
}

/// A candidate and reference GET for one example, including when both URLs
/// are identical in a Worker self-comparison.
struct Comparison<'a> {
	/// The route that supplies the case label and field comparison policy.
	route: &'a InventoryRoute,
	/// The GET URL for the server under test.
	candidate: Url,
	/// The equivalent GET URL for the reference server.
	reference: Url,
}

/// The status, CCC response headers, and body compared for a GET request.
struct ResponseSnapshot {
	/// The status returned before redirect handling.
	status: StatusCode,
	/// App-facing header values selected by the comparator.
	headers: HeaderMap,
	/// The body with documented runtime fields normalized.
	body: ResponseBody,
}

/// The body is compared as JSON when it parses as such, with object key order
/// ignored. Non-JSON data is compared byte for byte.
enum ResponseBody {
	/// Parsed response of arbitrary shape. The comparison tool inspects the
	/// wire value and does not define a schema for each of the routes.
	Json(serde_json::Value),
	/// The original contents when the response is not JSON.
	Bytes(bytes::Bytes),
}
