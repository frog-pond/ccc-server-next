//! Plans and runs paired requests for the e2e CLI. The CLI calls this module
//! with its base addresses and optional route filter. This module reads the
//! embedded reference inventory and uses the supplied HTTP client for requests.

use std::{
	collections::{BTreeMap, BTreeSet},
	error::Error as StdError,
	fmt,
	io::{self, Write},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use reqwest::{
	header::{HeaderMap, HeaderValue, CACHE_CONTROL, CONTENT_TYPE, ETAG, LINK, LOCATION},
	Client, StatusCode, Url,
};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::Value;
use similar::TextDiff;
use thiserror::Error;

/// The embedded rows of `docs/reference/routes.toml`.
#[derive(Debug, Deserialize)]
pub(super) struct Inventory {
	#[serde(rename = "route")]
	routes: Vec<InventoryRoute>,
}

/// The two campuses a Worker or a historical host can serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Campus {
	StOlaf,
	Carleton,
}

/// The three values of an inventory row's campus field.
#[derive(Debug, Deserialize)]
enum InventoryCampus {
	#[serde(rename = "")]
	Host,
	#[serde(rename = "edu.stolaf")]
	StOlaf,
	#[serde(rename = "edu.carleton")]
	Carleton,
}

/// Identifies either the host-level inventory or one campus's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
	Host,
	Campus(Campus),
}

impl From<InventoryCampus> for Scope {
	fn from(campus: InventoryCampus) -> Self {
		match campus {
			InventoryCampus::Host => Self::Host,
			InventoryCampus::StOlaf => Self::Campus(Campus::StOlaf),
			InventoryCampus::Carleton => Self::Campus(Campus::Carleton),
		}
	}
}

/// The methods in the inventory. Only GET is eligible for comparison.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum InventoryMethod {
	Get,
	Post,
}

/// The fields needed to plan and compare one route from the inventory.
#[derive(Debug, Deserialize)]
#[serde(try_from = "InventoryRouteInput")]
struct InventoryRoute {
	id: String,
	campus: Scope,
	path: String,
	methods: Vec<InventoryMethod>,
	availability: Availability,
	query: Vec<String>,
	examples: Vec<RequestExample>,
	volatile_json_fields: Vec<FieldSelector>,
	max_age_from_request_time: bool,
}

/// The address forms advertised for the row's path.
#[derive(Debug)]
enum Availability {
	Campus,
	CampusAndLegacy(String),
	LegacyOnly,
}

/// A property that can vary between responses, at the root or in every
/// object of a named array. Comparison keeps presence and nullability.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
enum FieldSelector {
	Field(String),
	EachInArray { array: String, field: String },
}

/// The TOML row. Documentary fields are recognized without decoding their
/// values. Unknown keys are errors, including misspelled comparison fields.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InventoryRouteInput {
	id: String,
	campus: InventoryCampus,
	path: String,
	methods: Vec<InventoryMethod>,
	legacy: Vec<String>,
	#[serde(default)]
	legacy_only: bool,
	query: Vec<String>,
	#[serde(default)]
	examples: Vec<RequestExample>,
	#[serde(default)]
	volatile_json_fields: Vec<FieldSelector>,
	/// Max-age can depend on the time until local midnight or the next kickoff.
	#[serde(default)]
	max_age_from_request_time: bool,
	#[serde(rename = "kind")]
	_kind: IgnoredAny,
	#[serde(rename = "sources")]
	_sources: IgnoredAny,
	#[serde(rename = "upstream_hosts")]
	_upstream_hosts: IgnoredAny,
	#[serde(rename = "shape")]
	_shape: IgnoredAny,
	#[serde(rename = "response")]
	_response: IgnoredAny,
	#[serde(rename = "errors")]
	_errors: IgnoredAny,
	#[serde(rename = "cache_control")]
	_cache_control: IgnoredAny,
	#[serde(rename = "history")]
	_history: IgnoredAny,
	#[serde(rename = "tests")]
	_tests: IgnoredAny,
	#[serde(rename = "fixtures")]
	_fixtures: IgnoredAny,
	#[serde(rename = "cite")]
	_cite: IgnoredAny,
	#[serde(rename = "notes")]
	_notes: IgnoredAny,
}

/// Invalid combinations and selectors in otherwise well-formed inventory TOML.
#[derive(Debug, Error)]
enum InventoryDecodeError {
	#[error("{route}: a legacy-only route cannot declare a legacy alias")]
	LegacyOnlyAlias { route: String },
	#[error("{route}: expected at most one legacy alias")]
	MultipleLegacyAliases { route: String },
	#[error("invalid volatile JSON field selector {0:?}")]
	InvalidSelector(String),
}

impl TryFrom<InventoryRouteInput> for InventoryRoute {
	type Error = InventoryDecodeError;

	fn try_from(row: InventoryRouteInput) -> Result<Self, Self::Error> {
		let mut legacy = row.legacy.into_iter();
		let availability = match (row.legacy_only, legacy.next(), legacy.next()) {
			(false, None, None) => Availability::Campus,
			(false, Some(path), None) => Availability::CampusAndLegacy(path),
			(true, None, None) => Availability::LegacyOnly,
			(true, _, _) => return Err(InventoryDecodeError::LegacyOnlyAlias { route: row.id }),
			(false, _, Some(_)) => {
				return Err(InventoryDecodeError::MultipleLegacyAliases { route: row.id })
			}
		};
		Ok(Self {
			id: row.id,
			campus: row.campus.into(),
			path: row.path,
			methods: row.methods,
			availability,
			query: row.query,
			examples: row.examples,
			volatile_json_fields: row.volatile_json_fields,
			max_age_from_request_time: row.max_age_from_request_time,
		})
	}
}

impl TryFrom<String> for FieldSelector {
	type Error = InventoryDecodeError;

	fn try_from(selector: String) -> Result<Self, Self::Error> {
		fn property(name: &str) -> bool {
			!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
		}

		match selector.split_once("[*].") {
			Some((array, field)) if property(array) && property(field) => Ok(Self::EachInArray {
				array: array.to_owned(),
				field: field.to_owned(),
			}),
			None if property(&selector) => Ok(Self::Field(selector)),
			_ => Err(InventoryDecodeError::InvalidSelector(selector)),
		}
	}
}

/// One complete set of path substitutions and query parameters.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestExample {
	#[serde(default)]
	path: BTreeMap<String, String>,
	#[serde(default)]
	query: BTreeMap<String, String>,
}

/// A validated HTTP base, with the campus carried by campus and legacy URLs.
#[derive(Debug)]
pub(super) struct BaseAddress(Address);

#[derive(Debug)]
enum Address {
	Host {
		origin: Url,
	},
	Campus {
		base: Url,
		campus: Campus,
	},
	Legacy {
		base: Url,
		campus: Campus,
		mount: LegacyMount,
	},
}

/// The prefix that legacy routes include in generated links and listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LegacyMount {
	CampusPrefix,
	BareHost,
}

/// Labels the command-line argument that was invalid.
#[derive(Debug, Clone, Copy)]
pub(super) enum Side {
	Candidate,
	Reference,
}

/// Invalid input reported before any HTTP requests are sent.
#[derive(Debug, Error)]
pub(super) enum PlanError {
	#[error("could not decode the route inventory")]
	Inventory(#[from] toml::de::Error),
	#[error("{side} base is not a URL")]
	Url { side: Side, source: url::ParseError },
	#[error("{0} base must be an HTTP or HTTPS URL with a host")]
	Scheme(Side),
	#[error("{0} base must not contain credentials")]
	Credentials(Side),
	#[error("{0} base must not contain a query or fragment")]
	QueryOrFragment(Side),
	#[error("{0} base path must be /, /edu.<college>/, /edu.<college>/v1/ or /v1/")]
	BasePath(Side),
	#[error("{0} base ending in an unprefixed /v1/ needs a legacy campus hostname")]
	LegacyHost(Side),
	#[error("candidate and reference bases must select the same campus or both select host routes")]
	ScopeMismatch,
	#[error("both legacy bases must use the same mount form: /v1/ or /edu.<college>/v1/")]
	LegacyMountMismatch,
	#[error("{route} has a parameterized path but no examples")]
	NoExamples { route: String },
	#[error("{route} has no value for path parameter {name}")]
	MissingPathParameter { route: String, name: String },
	#[error("{route} has an unknown example parameter {name}")]
	UnknownParameter { route: String, name: String },
	#[error("{route} has an invalid URL path segment {segment:?}")]
	PathSegment { route: String, segment: String },
	#[error("{route} has an invalid legacy path")]
	LegacyPath { route: String },
	#[error("no comparable GET requests matched the route selection")]
	NoMatchingRoutes,
}

impl std::fmt::Display for Side {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str(match self {
			Self::Candidate => "candidate",
			Self::Reference => "reference",
		})
	}
}

/// Two independent GET requests for one inventory example.
#[derive(Debug)]
pub(super) struct Comparison<'a> {
	route: &'a InventoryRoute,
	candidate: Url,
	reference: Url,
}

/// A response as compared by this tool. On 200 responses with volatile JSON fields, each
/// `ETag` is verified against its original bytes. Other tags compare directly.
#[derive(Debug)]
struct ResponseSnapshot {
	status: StatusCode,
	headers: HeaderMap,
	body: ResponseBody,
}

/// JSON is compared structurally; other bodies are compared byte for byte.
#[derive(Debug, PartialEq, Eq)]
enum ResponseBody {
	Json(serde_json::Value),
	Bytes(bytes::Bytes),
}

/// Loads the inventory embedded in the e2e binary.
///
/// # Errors
/// Returns an error when the TOML does not match the inventory format.
pub(super) fn load_inventory() -> Result<Inventory, PlanError> {
	Ok(toml::from_str(include_str!(
		"../../docs/reference/routes.toml"
	))?)
}

/// Parses an origin or campus mount from one command-line argument.
///
/// # Errors
/// Returns the failing argument and the reason its URL is unsupported.
pub(super) fn parse_base(side: Side, input: &str) -> Result<BaseAddress, PlanError> {
	let mut url = Url::parse(input).map_err(|source| PlanError::Url { side, source })?;
	validate_base(side, &url)?;
	let path = url.path().trim_end_matches('/').to_owned();
	url.set_path(&format!("{path}/"));
	let address = match path.as_str() {
		"" => Address::Host { origin: url },
		"/edu.stolaf" => Address::Campus {
			base: url,
			campus: Campus::StOlaf,
		},
		"/edu.carleton" => Address::Campus {
			base: url,
			campus: Campus::Carleton,
		},
		"/edu.stolaf/v1" => Address::Legacy {
			base: url,
			campus: Campus::StOlaf,
			mount: LegacyMount::CampusPrefix,
		},
		"/edu.carleton/v1" => Address::Legacy {
			base: url,
			campus: Campus::Carleton,
			mount: LegacyMount::CampusPrefix,
		},
		"/v1" => {
			let campus = legacy_campus(&url).ok_or(PlanError::LegacyHost(side))?;
			Address::Legacy {
				base: url,
				campus,
				mount: LegacyMount::BareHost,
			}
		}
		_ => return Err(PlanError::BasePath(side)),
	};
	Ok(BaseAddress(address))
}

/// Builds both request URLs for each selected GET example.
///
/// # Errors
/// Returns an error for inconsistent scopes or legacy mounts, invalid
/// examples, or an empty plan.
pub(super) fn plan<'a>(
	inventory: &'a Inventory,
	candidate: &BaseAddress,
	reference: &BaseAddress,
	filter: Option<&str>,
) -> Result<Vec<Comparison<'a>>, PlanError> {
	let scope = candidate.0.scope();
	if scope != reference.0.scope() {
		return Err(PlanError::ScopeMismatch);
	}
	if let (Address::Legacy { mount: left, .. }, Address::Legacy { mount: right, .. }) =
		(&candidate.0, &reference.0)
	{
		if left != right {
			return Err(PlanError::LegacyMountMismatch);
		}
	}
	let mut comparisons = Vec::new();
	for route in &inventory.routes {
		if route.campus == scope
			&& route.methods.contains(&InventoryMethod::Get)
			&& route_matches(route, filter)
		{
			route.append_cases(&candidate.0, &reference.0, &mut comparisons)?;
		}
	}
	if comparisons.is_empty() {
		return Err(PlanError::NoMatchingRoutes);
	}
	Ok(comparisons)
}

async fn fetch(
	client: &Client,
	url: &Url,
	route: &InventoryRoute,
) -> Result<ResponseSnapshot, FetchError> {
	let mut response = client.get(url.clone()).send().await?;
	let status = response.status();
	let headers = std::mem::take(response.headers_mut());
	let bytes = response.bytes().await?;
	ResponseSnapshot::new(url, route, status, &headers, bytes)
}

#[derive(Debug, Error)]
enum FetchError {
	#[error(transparent)]
	Http(#[from] reqwest::Error),
	#[error("invalid ETag for the response body at {0}")]
	ETag(Url),
	#[error("invalid pagination Link for request URL {0}")]
	Link(Url),
}

fn validate_base(side: Side, url: &Url) -> Result<(), PlanError> {
	if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
		return Err(PlanError::Scheme(side));
	}
	if !url.username().is_empty() || url.password().is_some() {
		return Err(PlanError::Credentials(side));
	}
	if url.query().is_some() || url.fragment().is_some() {
		return Err(PlanError::QueryOrFragment(side));
	}
	Ok(())
}

fn legacy_campus(url: &Url) -> Option<Campus> {
	match url.host_str()?.split('.').next()? {
		"stolaf" | "xn--0s9h" => Some(Campus::StOlaf),
		"carleton" | "xn--vo8h" => Some(Campus::Carleton),
		_ => None,
	}
}

impl Address {
	fn scope(&self) -> Scope {
		match self {
			Self::Host { .. } => Scope::Host,
			Self::Campus { campus, .. } | Self::Legacy { campus, .. } => Scope::Campus(*campus),
		}
	}

	fn template<'a>(&self, route: &'a InventoryRoute) -> Result<Option<&'a str>, PlanError> {
		if !matches!(self, Self::Legacy { .. }) {
			return Ok(
				(!matches!(route.availability, Availability::LegacyOnly)).then_some(route.path.as_str()),
			);
		}
		let versioned = match &route.availability {
			Availability::Campus => return Ok(None),
			Availability::CampusAndLegacy(path) => path,
			Availability::LegacyOnly => &route.path,
		};
		versioned
			.strip_prefix("/v1/")
			.map(Some)
			.ok_or_else(|| PlanError::LegacyPath {
				route: route.id.clone(),
			})
	}

	fn url(&self) -> &Url {
		match self {
			Self::Host { origin } => origin,
			Self::Campus { base, .. } | Self::Legacy { base, .. } => base,
		}
	}
}

fn route_matches(route: &InventoryRoute, filter: Option<&str>) -> bool {
	filter.is_none_or(|name| {
		name == route.id
			|| name == route.path
			|| matches!(&route.availability, Availability::CampusAndLegacy(path) if path == name)
	})
}

impl InventoryRoute {
	fn append_cases<'a>(
		&'a self,
		candidate: &Address,
		reference: &Address,
		plan: &mut Vec<Comparison<'a>>,
	) -> Result<(), PlanError> {
		let (Some(candidate_path), Some(reference_path)) =
			(candidate.template(self)?, reference.template(self)?)
		else {
			return Ok(());
		};
		let default = RequestExample::default();
		let examples = self.examples_or_default(&default, candidate_path, reference_path)?;
		for example in examples {
			plan.push(Comparison {
				route: self,
				candidate: self.request_url(candidate.url(), candidate_path, example)?,
				reference: self.request_url(reference.url(), reference_path, example)?,
			});
		}
		Ok(())
	}

	fn examples_or_default<'a>(
		&'a self,
		default: &'a RequestExample,
		candidate_path: &str,
		reference_path: &str,
	) -> Result<&'a [RequestExample], PlanError> {
		if !self.examples.is_empty() {
			return Ok(&self.examples);
		}
		if [candidate_path, reference_path]
			.iter()
			.any(|path| path_parameter_names(path).next().is_some())
		{
			return Err(PlanError::NoExamples {
				route: self.id.clone(),
			});
		}
		Ok(std::slice::from_ref(default))
	}

	fn request_url(
		&self,
		base: &Url,
		template: &str,
		example: &RequestExample,
	) -> Result<Url, PlanError> {
		self.validate_example(template, example)?;
		let mut url = base.clone();
		let bad_segment = |segment: &str| PlanError::PathSegment {
			route: self.id.clone(),
			segment: segment.to_owned(),
		};
		if !template.trim_start_matches('/').is_empty() {
			let mut path = url
				.path_segments_mut()
				.map_err(|()| bad_segment(template))?;
			path.pop_if_empty();
			for segment in template.trim_start_matches('/').split('/') {
				let value = match segment.strip_prefix(':') {
					Some(name) => example
						.path
						.get(name)
						.ok_or_else(|| PlanError::MissingPathParameter {
							route: self.id.clone(),
							name: name.to_owned(),
						})?,
					None => segment,
				};
				if matches!(value, "" | "." | "..") {
					return Err(bad_segment(value));
				}
				path.push(value);
			}
		}
		if !example.query.is_empty() {
			url.query_pairs_mut().extend_pairs(&example.query);
		}
		Ok(url)
	}

	fn validate_example(&self, template: &str, example: &RequestExample) -> Result<(), PlanError> {
		let unknown = example
			.path
			.keys()
			.find(|name| !path_parameter_names(template).any(|part| part == *name))
			.or_else(|| example.query.keys().find(|name| !self.query.contains(name)));
		if let Some(name) = unknown {
			return Err(PlanError::UnknownParameter {
				route: self.id.clone(),
				name: name.clone(),
			});
		}
		Ok(())
	}
}

fn path_parameter_names(path: &str) -> impl Iterator<Item = &str> {
	path.split('/').filter_map(|part| part.strip_prefix(':'))
}

impl ResponseSnapshot {
	fn new(
		url: &Url,
		route: &InventoryRoute,
		status: StatusCode,
		raw_headers: &HeaderMap,
		bytes: bytes::Bytes,
	) -> Result<Self, FetchError> {
		let check_etag = status == StatusCode::OK && !route.volatile_json_fields.is_empty();
		if check_etag {
			verify_etag(url, raw_headers, &bytes)?;
		}
		let headers = compare_headers(url, raw_headers, check_etag)?;
		let body = match serde_json::from_slice::<Value>(&bytes) {
			Ok(mut value) => {
				for selector in &route.volatile_json_fields {
					normalize_field(&mut value, selector);
				}
				ResponseBody::Json(value)
			}
			Err(_) => ResponseBody::Bytes(bytes),
		};
		Ok(Self {
			status,
			headers,
			body,
		})
	}
}

impl fmt::Display for ResponseSnapshot {
	fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
		writeln!(out, "{}", self.status.as_u16())?;
		let mut headers: Vec<_> = self.headers.iter().collect();
		headers.sort_by_key(|(name, _)| name.as_str());
		for (name, value) in headers {
			writeln!(out, "{name}: {value:?}")?;
		}
		writeln!(out)?;
		match &self.body {
			ResponseBody::Json(value) => writeln!(out, "{value:#}"),
			ResponseBody::Bytes(bytes) => match std::str::from_utf8(bytes) {
				Ok(body) => writeln!(out, "{body}"),
				Err(_) => writeln!(out, "{bytes:?}"),
			},
		}
	}
}

fn verify_etag(url: &Url, headers: &HeaderMap, bytes: &[u8]) -> Result<(), FetchError> {
	let mut etags = headers.get_all(ETAG).into_iter();
	if let Some(tag) = etags.next() {
		let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
		let prefix = digest
			.as_ref()
			.get(..18)
			.ok_or_else(|| FetchError::ETag(url.clone()))?;
		let expected = format!("\"{}\"", URL_SAFE_NO_PAD.encode(prefix));
		if tag == expected.as_str() && etags.next().is_none() {
			return Ok(());
		}
	}
	Err(FetchError::ETag(url.clone()))
}

fn normalize_field(body: &mut Value, selector: &FieldSelector) {
	fn normalize(value: &mut Value) {
		match value {
			Value::String(text) => text.clear(),
			Value::Number(number) => *number = 0.into(),
			_ => {}
		}
	}

	match selector {
		FieldSelector::Field(field) => {
			if let Some(value) = body.get_mut(field) {
				normalize(value);
			}
		}
		FieldSelector::EachInArray { array, field } => {
			if let Some(items) = body.get_mut(array).and_then(Value::as_array_mut) {
				for value in items.iter_mut().filter_map(|item| item.get_mut(field)) {
					normalize(value);
				}
			}
		}
	}
}

fn compare_headers(url: &Url, raw: &HeaderMap, check_etag: bool) -> Result<HeaderMap, FetchError> {
	let mut headers = HeaderMap::new();
	for name in [
		CONTENT_TYPE,
		LOCATION,
		ETAG,
		CACHE_CONTROL,
		LINK,
		reqwest::header::HeaderName::from_static("cache-status"),
		reqwest::header::HeaderName::from_static("x-wp-total"),
		reqwest::header::HeaderName::from_static("x-wp-totalpages"),
	] {
		for value in raw.get_all(&name) {
			let normalized = match name {
				ETAG if check_etag => continue,
				LINK => normalize_link(url, value)?,
				_ => value.clone(),
			};
			headers.append(name.clone(), normalized);
		}
	}
	Ok(headers)
}

/// Maximum difference in Cache-Control max-age for marked 200 responses.
const MAX_AGE_TOLERANCE_SECONDS: u64 = 3;

/// Compares headers, allowing the marked max-age tolerance while preserving
/// exact comparison of other directives.
fn headers_match(
	candidate: &ResponseSnapshot,
	reference: &ResponseSnapshot,
	route: &InventoryRoute,
) -> bool {
	if candidate.headers == reference.headers {
		return true;
	}
	if !route.max_age_from_request_time
		|| candidate.status != StatusCode::OK
		|| reference.status != StatusCode::OK
		|| candidate.headers.len() != reference.headers.len()
	{
		return false;
	}
	candidate.headers.keys().all(|name| {
		let left = candidate.headers.get_all(name);
		let right = reference.headers.get_all(name);
		if name == CACHE_CONTROL {
			left.iter().count() == right.iter().count()
				&& left
					.iter()
					.zip(right.iter())
					.all(|(a, b)| cache_control_matches(a, b))
		} else {
			left.iter().eq(right.iter())
		}
	})
}

/// Extract the single numeric max-age value while retaining the exact bytes
/// of the rest of the header. Commas inside quoted directives are data.
fn max_age_parts(header: &HeaderValue) -> Option<(&str, u64, &str)> {
	let text = header.to_str().ok()?;
	let mut quoted = false;
	let mut escaped = false;
	let directives = text.split_inclusive(|c| {
		let delimiter = c == ',' && !quoted;
		if escaped {
			escaped = false;
		} else if c == '\\' && quoted {
			escaped = true;
		} else if c == '"' {
			quoted = !quoted;
		}
		delimiter
	});
	let mut offset = 0;
	let mut found = None;
	for directive in directives {
		if let Some((name, value)) = directive.trim_end_matches(',').split_once('=') {
			if name.trim().eq_ignore_ascii_case("max-age") {
				let value_trimmed = value.trim();
				let digits = if let Some(quoted) = value_trimmed.strip_prefix('"') {
					quoted.strip_suffix('"')?
				} else {
					value_trimmed
				};
				if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || found.is_some() {
					return None;
				}
				let start = offset + name.len() + 1 + value.find(digits)?;
				let end = start + digits.len();
				found = Some((text.get(..start)?, digits.parse().ok()?, text.get(end..)?));
			}
		}
		offset += directive.len();
	}
	found
}

fn cache_control_matches(candidate: &HeaderValue, reference: &HeaderValue) -> bool {
	if candidate == reference {
		return true;
	}
	match (max_age_parts(candidate), max_age_parts(reference)) {
		(Some((c_prefix, c_age, c_suffix)), Some((r_prefix, r_age, r_suffix))) => {
			c_prefix == r_prefix
				&& c_suffix == r_suffix
				&& c_age.abs_diff(r_age) <= MAX_AGE_TOLERANCE_SECONDS
		}
		_ => false,
	}
}

fn normalize_link(url: &Url, header: &HeaderValue) -> Result<HeaderValue, FetchError> {
	let invalid = || FetchError::Link(url.clone());
	let links = header
		.to_str()
		.map_err(|_| invalid())?
		.split(", ")
		.map(|link| normalized_link_target(url, link).ok_or_else(invalid))
		.collect::<Result<Vec<_>, _>>()?;
	HeaderValue::from_str(&links.join(", ")).map_err(|_| invalid())
}

fn normalized_link_target(request: &Url, link: &str) -> Option<String> {
	let (target, attributes) = link.strip_prefix('<')?.split_once('>')?;
	let rel = attributes
		.trim()
		.strip_prefix(';')?
		.trim_start()
		.strip_prefix("rel=\"")?
		.strip_suffix('"')?;
	if !matches!(rel, "first" | "prev" | "next" | "last") {
		return None;
	}
	let query = target.split_once('?').map_or("", |(_, query)| query);
	let target = request.join(target).ok()?;
	if target.origin() != request.origin()
		|| target.path() != request.path()
		|| target.fragment().is_some()
		|| !target.username().is_empty()
		|| target.password().is_some()
	{
		return None;
	}
	Some(format!("<{query}>; rel=\"{rel}\""))
}

/// Sends two GETs per case and reports every result, including matching HTTP
/// errors. The caller configures the client to preserve redirects.
///
/// # Errors
/// Returns an error if the result stream cannot be written.
pub(super) async fn compare(
	client: &Client,
	plan: &[Comparison<'_>],
	mut out: impl Write,
) -> io::Result<bool> {
	let mut failures = 0;
	let mut completed = BTreeSet::new();
	let mut errors_only = BTreeSet::new();
	for entry in plan {
		let (candidate, reference) = tokio::join!(
			fetch(client, &entry.candidate, entry.route),
			fetch(client, &entry.reference, entry.route)
		);
		match (candidate, reference) {
			(Ok(candidate), Ok(reference)) => {
				let id = entry.route.id.as_str();
				if is_http_error(candidate.status) && is_http_error(reference.status) {
					errors_only.insert(id);
				} else {
					completed.insert(id);
				}
				failures += usize::from(report_pair(&mut out, entry, &candidate, &reference)?);
			}
			(candidate, reference) => {
				failures += 1;
				report_request_failures(&mut out, entry, [candidate, reference])?;
			}
		}
	}
	for route in errors_only.difference(&completed) {
		writeln!(out, "Only HTTP errors observed: {route}")?;
	}
	writeln!(out, "{} comparisons, {failures} failed", plan.len())?;
	Ok(failures == 0)
}

fn is_http_error(status: StatusCode) -> bool {
	status.is_client_error() || status.is_server_error()
}

fn report_request_failures(
	mut out: impl Write,
	entry: &Comparison<'_>,
	results: [Result<ResponseSnapshot, FetchError>; 2],
) -> io::Result<()> {
	for ((side, url), result) in [
		(Side::Candidate, &entry.candidate),
		(Side::Reference, &entry.reference),
	]
	.into_iter()
	.zip(results)
	{
		if let Err(error) = result {
			write!(out, "{} {side} {url}: ", entry.route.id)?;
			write_error_chain(&mut out, &error)?;
		}
	}
	Ok(())
}

fn report_pair(
	mut out: impl Write,
	entry: &Comparison<'_>,
	candidate: &ResponseSnapshot,
	reference: &ResponseSnapshot,
) -> io::Result<bool> {
	writeln!(
		out,
		"{} {} — candidate {}, reference {}",
		entry.route.id,
		entry.candidate,
		candidate.status.as_u16(),
		reference.status.as_u16()
	)?;
	if candidate.status == reference.status
		&& candidate.body == reference.body
		&& headers_match(candidate, reference, entry.route)
	{
		return Ok(false);
	}
	let reference_text = reference.to_string();
	let candidate_text = candidate.to_string();
	let diff = TextDiff::from_lines(&reference_text, &candidate_text);
	write!(
		out,
		"{}",
		diff
			.unified_diff()
			.header(entry.reference.as_str(), entry.candidate.as_str())
	)?;
	Ok(true)
}

/// Writes an error and each nested cause to the same diagnostic stream.
///
/// # Errors
/// Returns an error if the stream cannot be written.
pub(super) fn write_error_chain(mut out: impl Write, error: &dyn StdError) -> io::Result<()> {
	writeln!(out, "{error}")?;
	let mut cause = error.source();
	while let Some(error) = cause {
		writeln!(out, "  caused by {error}")?;
		cause = error.source();
	}
	Ok(())
}

#[cfg(test)]
mod tests;
