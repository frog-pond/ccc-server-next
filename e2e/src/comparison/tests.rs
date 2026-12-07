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
		let legacy_cases = plan(&inventory, &prefixed, &prefixed, None).expect("legacy plan");

		for route in inventory
			.routes
			.iter()
			.filter(|route| route.campus == modern.0.scope())
		{
			assert_eq!(
				modern_cases.iter().any(|case| case.route.id == route.id),
				!matches!(route.availability, Availability::LegacyOnly),
				"{}",
				route.id
			);
			assert_eq!(
				legacy_cases.iter().any(|case| case.route.id == route.id),
				!matches!(route.availability, Availability::Campus),
				"{}",
				route.id
			);
		}

		let legacy_prefix = format!("/{campus}/v1/");
		for entry in &legacy_cases {
			assert!(entry.candidate.path().starts_with(&legacy_prefix));
			assert!(entry.reference.path().starts_with(&legacy_prefix));
			assert!(!entry.candidate.path().contains("/v1/v1/"));
		}

		for (base, path) in [
			(&prefixed, format!("/{campus}/v1/routes")),
			(&historical, "/v1/routes".to_owned()),
		] {
			let listings = plan(&inventory, base, base, Some("/v1/routes")).expect("legacy listing");
			let [listing] = listings.as_slice() else {
				panic!("expected exactly one legacy listing");
			};
			assert_eq!(listing.candidate.path(), path);
			assert_eq!(listing.reference.path(), path);
		}
		assert!(matches!(
			plan(&inventory, &prefixed, &historical, None),
			Err(PlanError::LegacyMountMismatch)
		));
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

	// Mutate the first legacy-only row rather than a host route's empty alias.
	let (before, row) = input
		.split_once("legacy_only = true")
		.expect("legacy-only row");
	let conflicting_alias = format!(
		"{before}legacy_only = true{}",
		row.replacen("legacy = []", "legacy = ['/v1/routes']", 1)
	);
	assert!(toml::from_str::<Inventory>(&conflicting_alias).is_err());
	let invalid_selector = input.replacen("postings[*].firstSeenAt", "postings[0].firstSeenAt", 1);
	assert_ne!(invalid_selector, input);
	assert!(toml::from_str::<Inventory>(&invalid_selector).is_err());
	let unknown_campus = input.replacen("campus = \"edu.stolaf\"", "campus = \"edu.other\"", 1);
	assert!(toml::from_str::<Inventory>(&unknown_campus).is_err());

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
		"</edu.stolaf/streams/search?query=choir&count=1&offset=1>; rel=\"next\"",
	);
	let legacy_link =
		HeaderValue::from_static("</v1/streams/search?query=choir&count=1&offset=1>; rel=\"next\"");
	let changed_rel =
		HeaderValue::from_static("</v1/streams/search?query=choir&count=1&offset=1>; rel=\"last\"");
	assert_eq!(
		normalize_link(&campus, &campus_link).expect("campus Link"),
		normalize_link(&legacy, &legacy_link).expect("legacy Link")
	);
	assert_ne!(
		normalize_link(&legacy, &changed_rel).expect("last Link"),
		normalize_link(&legacy, &legacy_link).expect("next Link")
	);
	assert!(normalize_link(&campus, &legacy_link).is_err());
	let reordered_query =
		HeaderValue::from_static("</v1/streams/search?count=1&query=choir&offset=1>; rel=\"next\"");
	assert_ne!(
		normalize_link(&legacy, &legacy_link).expect("next Link"),
		normalize_link(&legacy, &reordered_query).expect("reordered query")
	);
	let ordered_links = HeaderValue::from_static(
        "</v1/streams/search?query=choir&count=1&offset=1>; rel=\"next\", </v1/streams/search?query=choir&count=1&offset=2>; rel=\"last\"",
    );
	let reversed_links = HeaderValue::from_static(
        "</v1/streams/search?query=choir&count=1&offset=2>; rel=\"last\", </v1/streams/search?query=choir&count=1&offset=1>; rel=\"next\"",
    );
	assert_ne!(
		normalize_link(&legacy, &ordered_links).expect("ordered links"),
		normalize_link(&legacy, &reversed_links).expect("reversed links")
	);
}

#[test]
fn compares_first_page_links_without_a_query() {
	let campus =
		Url::parse("https://example.org/edu.stolaf/news/mess/wp/v2/posts?page=2").expect("campus URL");
	let legacy =
		Url::parse("https://stolaf.example/v1/news/mess/wp/v2/posts?page=2").expect("legacy URL");
	let campus_link = HeaderValue::from_static("</edu.stolaf/news/mess/wp/v2/posts>; rel=\"first\"");
	let legacy_link = HeaderValue::from_static("</v1/news/mess/wp/v2/posts>; rel=\"first\"");
	let first = normalize_link(&campus, &campus_link).expect("campus first Link");
	assert_eq!(first, "<>; rel=\"first\"");
	assert_eq!(
		first,
		normalize_link(&legacy, &legacy_link).expect("legacy first Link")
	);
}

#[test]
fn only_allows_small_max_age_differences_for_marked_successes() {
	let inventory = load_inventory().expect("inventory");
	let marked = inventory
		.routes
		.iter()
		.find(|route| route.id == "edu.stolaf/food/menu/:cafeId")
		.expect("menu route");
	let unmarked = inventory
		.routes
		.iter()
		.find(|route| route.id == "edu.stolaf/streams/search")
		.expect("search route");
	let snapshot = |status, cache_control| {
		let mut headers = HeaderMap::new();
		headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache_control));
		ResponseSnapshot {
			status,
			headers,
			body: ResponseBody::Bytes(bytes::Bytes::new()),
		}
	};
	let age_600 = snapshot(StatusCode::OK, "public, max-age=600");
	let age_597 = snapshot(StatusCode::OK, "public, max-age=597");
	let fallback = snapshot(StatusCode::OK, "public, max-age=60");
	let private = snapshot(StatusCode::OK, "private, max-age=597");
	assert!(headers_match(&age_600, &age_597, marked));
	assert!(!headers_match(&age_600, &fallback, marked));
	assert!(!headers_match(&age_600, &private, marked));
	assert!(!headers_match(&age_600, &age_597, unmarked));
	let error_60 = snapshot(StatusCode::BAD_GATEWAY, "public, max-age=60");
	let error_59 = snapshot(StatusCode::BAD_GATEWAY, "public, max-age=59");
	assert!(!headers_match(&error_60, &error_59, marked));
}

#[test]
fn normalizes_posting_timestamps_without_hiding_absence_or_null() {
	let mut body = serde_json::json!({"postings":[
		{"detailUpdatedAt":"2026-12-06","firstSeenAt":"first"},
		{"detailUpdatedAt":null},
		{}
	]});
	let selector =
		FieldSelector::try_from("postings[*].detailUpdatedAt".to_owned()).expect("selector");
	normalize_field(&mut body, &selector);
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
	assert!(verify_etag(&url, &headers, b"abc").is_ok());
	assert!(verify_etag(&url, &headers, b"def").is_err());
	assert!(verify_etag(&url, &HeaderMap::new(), b"abc").is_err());
}

#[test]
fn compares_etags_directly_on_error_responses() {
	let inventory = load_inventory().expect("inventory");
	let route = inventory
		.routes
		.iter()
		.find(|route| route.id == "edu.stolaf/bonapp/:cafeId")
		.expect("BonApp route");
	let url = Url::parse("https://example.org/edu.stolaf/bonapp/261").expect("URL");
	let snapshot = |headers: &HeaderMap| {
		ResponseSnapshot::new(
			&url,
			route,
			StatusCode::NOT_FOUND,
			headers,
			bytes::Bytes::from_static(b"not found"),
		)
		.expect("404 snapshot")
	};
	let missing = HeaderMap::new();
	let mut tagged = HeaderMap::new();
	tagged.insert(ETAG, HeaderValue::from_static("\"error-tag\""));
	assert!(!headers_match(
		&snapshot(&missing),
		&snapshot(&tagged),
		route
	));
	let first_tag = snapshot(&tagged);
	tagged.insert(ETAG, HeaderValue::from_static("\"other-error-tag\""));
	assert!(!headers_match(&first_tag, &snapshot(&tagged), route));
}

#[test]
fn dropping_cache_status_changes_the_comparison() {
	let inventory = load_inventory().expect("inventory");
	let route = inventory
		.routes
		.iter()
		.find(|route| route.id == "edu.stolaf/news/mess/wp/v2/:resource")
		.expect("WordPress route");
	let url = Url::parse("https://example.org/edu.stolaf/news/mess/wp/v2/posts").expect("URL");
	let snapshot = |headers: &HeaderMap| {
		ResponseSnapshot::new(
			&url,
			route,
			StatusCode::OK,
			headers,
			bytes::Bytes::from_static(b"[]"),
		)
		.expect("WordPress snapshot")
	};
	let missing = HeaderMap::new();
	let mut stale = HeaderMap::new();
	stale.insert(
		"cache-status",
		HeaderValue::from_static("ccc-server; hit; detail=stale"),
	);
	assert!(!headers_match(
		&snapshot(&missing),
		&snapshot(&stale),
		route
	));
}

#[test]
fn reports_nested_error_causes() {
	#[derive(Debug, Error)]
	#[error("{message}")]
	struct TestError<'a> {
		message: &'a str,
		#[source]
		cause: Option<&'static TestError<'static>>,
	}

	static ROOT: TestError<'static> = TestError {
		message: "connection refused",
		cause: None,
	};
	static MIDDLE: TestError<'static> = TestError {
		message: "connection failed",
		cause: Some(&ROOT),
	};
	let request = TestError {
		message: "request failed",
		cause: Some(&MIDDLE),
	};
	let mut output = Vec::new();
	write_error_chain(&mut output, &request).expect("diagnostic");
	let text = String::from_utf8(output).expect("UTF-8 diagnostic");
	assert_eq!(
		text,
		"request failed\n  caused by connection failed\n  caused by connection refused\n"
	);
}
