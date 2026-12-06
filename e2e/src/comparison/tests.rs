use super::*;

fn base(url: &str) -> BaseAddress {
	parse_base(Side::Candidate, url).expect("base address")
}

#[test]
fn plans_every_get_route_for_host_and_both_campuses() {
	let inventory = load_inventory().expect("embedded inventory");
	let host = base("http://localhost:8080");
	let host_plan = plan(&inventory, &host, &host, None).expect("host plan");
	assert_eq!(
		host_plan
			.iter()
			.map(|case| case.candidate.path())
			.collect::<Vec<_>>(),
		["/", "/ping", "/previews"]
	);

	for (host, campus) in [("stolaf", "edu.stolaf"), ("carleton", "edu.carleton")] {
		let modern = base(&format!("http://localhost:8080/{campus}"));
		let prefixed = base(&format!("http://localhost:8080/{campus}/v1/"));
		let historical = base(&format!("https://{host}.example/v1"));
		let modern_cases = plan(&inventory, &modern, &modern, None).expect("modern plan");
		let legacy_cases = plan(&inventory, &prefixed, &historical, None).expect("legacy plan");

		for route in inventory
			.routes
			.iter()
			.filter(|route| route.campus == modern.0.scope())
		{
			assert_eq!(
				modern_cases.iter().any(|case| case.route.id == route.id),
				!route.legacy_only,
				"{}",
				route.id
			);
			assert_eq!(
				legacy_cases.iter().any(|case| case.route.id == route.id),
				route.legacy_only || route.legacy.is_some(),
				"{}",
				route.id
			);
		}

		let legacy_prefix = format!("/{campus}/v1/");
		for entry in &legacy_cases {
			assert!(entry.candidate.path().starts_with(&legacy_prefix));
			assert!(entry.reference.path().starts_with("/v1/"));
			assert!(!entry.candidate.path().contains("/v1/v1/"));
		}

		let listings =
			plan(&inventory, &prefixed, &historical, Some("/v1/routes")).expect("legacy listing");
		let [listing] = listings.as_slice() else {
			panic!("expected exactly one legacy listing");
		};
		assert_eq!(listing.candidate.path(), format!("/{campus}/v1/routes"));
		assert_eq!(listing.reference.path(), "/v1/routes");
		assert!(matches!(
			plan(&inventory, &modern, &modern, Some("/v1/routes")),
			Err(PlanError::NoMatchingRoutes)
		));
	}
}

#[test]
fn plans_the_stream_search_query() {
	let inventory = load_inventory().expect("inventory");
	let modern = base("http://localhost/edu.stolaf");
	let legacy = base("http://localhost/edu.stolaf/v1/");
	let cases = plan(&inventory, &modern, &legacy, Some("/streams/search")).expect("search plan");
	let [case] = cases.as_slice() else {
		panic!("expected one search example");
	};
	assert_eq!(
		case.candidate.as_str(),
		"http://localhost/edu.stolaf/streams/search?count=1&query=choir"
	);
	assert_eq!(
		case.reference.as_str(),
		"http://localhost/edu.stolaf/v1/streams/search?count=1&query=choir"
	);
}

#[test]
fn a_bad_inventory_cannot_silently_drop_a_route() {
	let input = include_str!("../../../docs/reference/routes.toml");
	assert!(toml::from_str::<Inventory>(&input.replacen(
		"max_age_from_request_time = true",
		"max_gae = true",
		1
	))
	.is_err());
	assert!(toml::from_str::<Inventory>(&input.replacen(
		"legacy = []",
		"legacy = ['/v1/a', '/v1/b']",
		1
	))
	.is_err());

	let mut inventory = load_inventory().expect("inventory");
	let record = inventory
		.routes
		.iter_mut()
		.find(|row| row.id == "edu.stolaf/food/menu/:cafeId")
		.expect("menu");
	record.examples.clear();
	let modern = base("http://localhost/edu.stolaf");
	assert!(matches!(
		plan(&inventory, &modern, &modern, Some("/food/menu/:cafeId")),
		Err(PlanError::NoExamples { .. })
	));
}

#[test]
fn rejects_mismatched_scopes_and_labels_the_bad_argument() {
	let inventory = load_inventory().expect("inventory");
	let stolaf = base("http://localhost/edu.stolaf");
	let carleton = base("http://localhost/edu.carleton/v1");
	assert!(matches!(
		plan(&inventory, &stolaf, &carleton, None),
		Err(PlanError::ScopeMismatch)
	));
	assert!(matches!(
		parse_base(Side::Reference, "not a URL"),
		Err(PlanError::Url {
			side: Side::Reference,
			..
		})
	));
	assert!(matches!(
		parse_base(Side::Candidate, "http://localhost/v1"),
		Err(PlanError::LegacyHost(Side::Candidate))
	));
}

#[test]
fn compares_links_after_validating_their_request_paths() {
	let campus = Url::parse("https://example.org/edu.stolaf/streams/search?query=choir&count=1")
		.expect("campus URL");
	let legacy =
		Url::parse("https://stolaf.example/v1/streams/search?query=choir&count=1").expect("legacy URL");
	let campus_link = HeaderValue::from_static(
		"</edu.stolaf/streams/search?query=choir&offset=1&count=1>; rel=\"next\"",
	);
	let legacy_link =
		HeaderValue::from_static("</v1/streams/search?count=1&query=choir&offset=1>; rel=\"next\"");
	let changed_rel =
		HeaderValue::from_static("</v1/streams/search?count=1&query=choir&offset=1>; rel=\"last\"");
	assert_eq!(
		normalize_link(&campus, &campus_link).expect("campus Link"),
		normalize_link(&legacy, &legacy_link).expect("legacy Link")
	);
	assert_ne!(
		normalize_link(&legacy, &changed_rel).expect("last Link"),
		normalize_link(&legacy, &legacy_link).expect("next Link")
	);
	assert!(normalize_link(&campus, &legacy_link).is_err());
}

#[test]
fn preserves_the_other_cache_control_directives() {
	let a = HeaderValue::from_static("public, max-age=500, stale-if-error=60");
	let b = HeaderValue::from_static("public, max-age=490, stale-if-error=60");
	let c = HeaderValue::from_static("public, max-age=490, stale-if-error=90");
	assert_eq!(normalize_max_age(&a), normalize_max_age(&b));
	assert_ne!(normalize_max_age(&a), normalize_max_age(&c));
}

#[test]
fn normalizes_posting_timestamps_without_hiding_absence_or_null() {
	let mut body = serde_json::json!({"postings":[
		{"detailUpdatedAt":"2026-12-06","firstSeenAt":"first"},
		{"detailUpdatedAt":null},
		{}
	]});
	normalize_field(&mut body, "postings[*].detailUpdatedAt");
	assert_eq!(
		body,
		serde_json::json!({"postings":[
			{"detailUpdatedAt":"","firstSeenAt":"first"},
			{"detailUpdatedAt":null},
			{}
		]})
	);
}

#[test]
fn checks_volatile_route_etags_against_original_bytes() {
	let url = Url::parse("https://example.org/edu.stolaf/bonapp/261").expect("URL");
	let mut headers = HeaderMap::new();
	// First 18 bytes of SHA-256("abc"), as base64url without padding.
	headers.insert(
		ETAG,
		HeaderValue::from_static("\"ungWv48Bz-pBQUDeXa4iI7AD\""),
	);
	assert!(verify_etag(&url, StatusCode::OK, &headers, b"abc").is_ok());
	assert!(verify_etag(&url, StatusCode::OK, &headers, b"def").is_err());
	assert!(verify_etag(&url, StatusCode::OK, &HeaderMap::new(), b"abc").is_err());
	assert!(verify_etag(&url, StatusCode::NOT_FOUND, &HeaderMap::new(), b"abc").is_ok());
}
