use std::{collections::HashMap, fmt::Write as _};

use super::*;

#[derive(Default)]
struct Authority {
    html_calls: Vec<String>,
    alias_calls: Vec<String>,
    slug_calls: Vec<String>,
    parse_calls: Vec<(String, String)>,
}

struct ParsedUrl {
    hash: String,
    hostname: String,
    origin: String,
    pathname: String,
    search: String,
}

impl WsfBulletinNormalizationAuthority for Authority {
    type HtmlError = &'static str;
    type ParsedUrl = ParsedUrl;

    // mirror the reviewed installed converter only for declared source fixtures
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        self.html_calls.push(html.to_owned());
        match html {
            "<p>Fixture &amp; details</p>" => Ok("Fixture & details".to_owned()),
            "<p>Updated HTML</p>" => Ok("Updated HTML".to_owned()),
            "<p>Slip closed</p>" => Ok("Slip closed".to_owned()),
            "broken" => Err("convert"),
            _ => Ok(String::new()),
        }
    }

    // resolve aliases from the actual source fixture's hydrated terminal catalog
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        self.alias_calls.push(alias.to_owned());
        match alias.to_ascii_lowercase().as_str() {
            "muk" => Some("MUK".to_owned()),
            "cli" => Some("CLI".to_owned()),
            "empty" => Some(String::new()),
            _ => None,
        }
    }

    // expose only the two static manifest facts exercised by the source oracle
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        self.slug_calls.push(terminal_id.to_owned());
        match terminal_id {
            "14" => Some("mukilteo".to_owned()),
            "3" => Some("bainbridge".to_owned()),
            _ => None,
        }
    }

    // return reviewed WHATWG fixture observations rather than parsing URLs here
    fn parse_whatwg_url(&mut self, url: &str, base: &str) -> Option<Self::ParsedUrl> {
        self.parse_calls.push((url.to_owned(), base.to_owned()));
        // the actual WHATWG parser rejects this malformed authority
        if url == "http://[" {
            return None;
        }
        // preserve the actual parser's absolute, scheme-relative and base-relative cases
        let (origin, hostname, remainder) = if let Some(remainder) = url.strip_prefix("https://") {
            let (hostname, path) = remainder.split_once('/').unwrap_or((remainder, ""));
            (
                format!("https://{hostname}"),
                hostname.to_owned(),
                format!("/{path}"),
            )
        } else if let Some(remainder) = url.strip_prefix("//") {
            let (hostname, path) = remainder.split_once('/').unwrap_or((remainder, ""));
            (
                format!("https://{hostname}"),
                hostname.to_owned(),
                format!("/{path}"),
            )
        } else {
            // a relative reference resolves against the fixed Ferry FYI origin
            let remainder = if url.starts_with('/') {
                url.to_owned()
            } else {
                format!("/{url}")
            };
            (
                "https://ferry.fyi".to_owned(),
                "ferry.fyi".to_owned(),
                remainder,
            )
        };
        let (without_hash, hash) = remainder
            .split_once('#')
            .map_or((remainder.as_str(), ""), |(path, hash)| (path, hash));
        let (pathname, search) = without_hash
            .split_once('?')
            .map_or((without_hash, ""), |(path, search)| (path, search));
        Some(ParsedUrl {
            // JSON fragments retain their source marker when present
            hash: if hash.is_empty() {
                String::new()
            } else {
                format!("#{hash}")
            },
            hostname,
            origin,
            pathname: pathname.to_owned(),
            // JSON queries retain their source marker when present
            search: if search.is_empty() {
                String::new()
            } else {
                format!("?{search}")
            },
        })
    }

    // expose the parsed fixture hostname
    fn whatwg_hostname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hostname.clone()
    }

    // expose the parsed fixture pathname
    fn whatwg_pathname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.pathname.clone()
    }

    // expose the parsed fixture query
    fn whatwg_search(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.search.clone()
    }

    // expose the parsed fixture fragment
    fn whatwg_hash(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hash.clone()
    }

    // mutate only the parsed fixture pathname
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        parsed.pathname = pathname.to_owned();
    }

    // serialize the parsed fixture after pathname mutation
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        format!(
            "{}{}{}{}",
            parsed.origin, parsed.pathname, parsed.search, parsed.hash
        )
    }

    // match hostnames whose actual public SSR host profile is exactly Ferry FYI
    fn is_ferry_fyi_public_host(&mut self, hostname: &str) -> bool {
        matches!(hostname, "ferry.fyi" | "dev.ferry.fyi")
    }
}

/// Construct the exact primary model-cache oracle input.
fn source_input() -> WsfBulletinInput {
    WsfBulletinInput {
        body_html: "<p>Fixture &amp; details</p>".to_owned(),
        body_text: None,
        date: 1_795_550_410.0,
        terminal_id: "14".to_owned(),
        title: "MUK/CLI - Alert - Terminal closure".to_owned(),
        url: Some("/14/alerts?mode=fixture#note".to_owned()),
    }
}

/// Project normalized fields in the actual Node oracle's stable order.
fn normalized_view(bulletin: &WsfCachedBulletin, route_prefix: &str) -> Vec<String> {
    vec![
        bulletin.id.clone(),
        bulletin.raw_title.clone(),
        bulletin.title.clone(),
        bulletin.body_text.clone(),
        match bulletin.level {
            WsfBulletinLevel::High => "high",
            WsfBulletinLevel::Info => "info",
            WsfBulletinLevel::Low => "low",
        }
        .to_owned(),
        bulletin.ignore_all.to_string(),
        route_prefix.to_owned(),
        bulletin.url.clone().unwrap_or_default(),
    ]
}

/// Encode one observed test string as deterministic JSON without a new dependency.
fn json_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    // escape only JSON syntax and control characters while preserving fixture text
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{0008}' => output.push_str("\\b"),
            '\u{000C}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if control <= '\u{001F}' => {
                write!(output, "\\u{:04x}", u32::from(control)).expect("String writes cannot fail");
            }
            other => output.push(other),
        }
    }
    output.push('"');
    output
}

/// Encode one ordered string collection as a JSON array.
fn json_strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| json_string(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// Return the exact wire literal for one observed normalized level.
const fn level_text(level: WsfBulletinLevel) -> &'static str {
    match level {
        WsfBulletinLevel::High => "high",
        WsfBulletinLevel::Info => "info",
        WsfBulletinLevel::Low => "low",
    }
}

/// Encode one observed private model view in the Node oracle's field order.
fn bulletin_view_json(bulletin: &WsfCachedBulletin, route_prefix: &str) -> String {
    format!(
        "[{},{},{},{},{},{},{},{}]",
        json_string(&bulletin.id),
        json_string(&bulletin.raw_title),
        json_string(&bulletin.title),
        json_string(&bulletin.body_text),
        json_string(level_text(bulletin.level)),
        bulletin.ignore_all,
        json_string(route_prefix),
        bulletin
            .url
            .as_deref()
            .map_or("null".to_owned(), json_string),
    )
}

/// Encode the actual prepared creation payload without claiming queue execution.
fn notification_json(notification: &WsfBulletinNotification) -> String {
    format!(
        "[{},{},{},{},{},{}]",
        json_string(&notification.body_text),
        json_string(level_text(notification.level)),
        notification.ignore_all,
        json_string(&notification.route_prefix),
        json_string(&notification.title),
        notification
            .url
            .as_deref()
            .map_or("null".to_owned(), json_string),
    )
}

/// Encode one actual public serialization result with optional URL omission.
fn serialized_json(serialized: &WsfSerializedBulletin) -> String {
    let optional_url = serialized
        .url
        .as_deref()
        .map(|url| format!(",\"url\":{}", json_string(url)))
        .unwrap_or_default();
    format!(
        "{{\"bodyHTML\":{},\"bodyText\":{},\"date\":{},\"level\":{},\"routePrefix\":{},\"terminalId\":{},\"title\":{}{optional_url}}}",
        json_string(&serialized.body_html),
        json_string(&serialized.body_text),
        serialized.date,
        json_string(level_text(serialized.level)),
        json_string(&serialized.route_prefix),
        json_string(&serialized.terminal_id),
        json_string(&serialized.title),
    )
}

#[test]
fn creation_and_update_match_actual_model_cache_identity_and_handoff() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::default();
    let mut created = cache
        .get_or_update(&source_input(), &mut authority)
        .expect("source fixture normalizes");
    assert!(created.was_created);
    let creation = created
        .creation_notification
        .take()
        .expect("new constructor transfers notification custody");
    let created_snapshot = created.bulletin.snapshot();
    let created_view = normalized_view(&created_snapshot, "MUK/CLI");
    let created_json = bulletin_view_json(&created_snapshot, "MUK/CLI");

    let mut updated_input = source_input();
    updated_input.body_html = "<p>Updated HTML</p>".to_owned();
    updated_input.body_text = Some("Updated text".to_owned());
    updated_input.url = Some("https://ferry.fyi/14/alerts".to_owned());
    let updated = cache
        .get_or_update(&updated_input, &mut authority)
        .expect("source update normalizes");

    assert!(!updated.was_created);
    assert!(updated.creation_notification.is_none());
    let same_handle = created.bulletin.same_object(&updated.bulletin);
    assert!(same_handle);
    let WsfBulletinCreationPreparation::Ready(notification) = creation
        .prepare(1_795_550_400.0, &mut authority)
        .expect("source guard accepts new bulletin")
    else {
        panic!("new high bulletin must reach recipient query")
    };
    assert_eq!(notification.body_text, "Fixture & details");
    assert_eq!(
        notification.url.as_deref(),
        Some("/mukilteo/alerts?mode=fixture#note")
    );
    assert_eq!(notification.route_prefix, "MUK/CLI");
    let notification_json = notification_json(&notification);
    assert_eq!(
        created_view,
        [
            "14-1795550410-MUK/CLI - Alert - Terminal closure",
            "MUK/CLI - Alert - Terminal closure",
            "Terminal closure",
            "Fixture & details",
            "high",
            "false",
            "MUK/CLI",
            "/mukilteo/alerts?mode=fixture#note",
        ]
    );
    assert_eq!(
        normalized_view(&updated.bulletin.snapshot(), "MUK/CLI"),
        [
            "14-1795550410-MUK/CLI - Alert - Terminal closure",
            "MUK/CLI - Alert - Terminal closure",
            "Terminal closure",
            "Updated text",
            "high",
            "false",
            "MUK/CLI",
            "https://ferry.fyi/mukilteo/alerts",
        ]
    );
    assert_eq!(cache.ordered_handles().len(), 1);
    assert_eq!(authority.html_calls, ["<p>Fixture &amp; details</p>"]);
    let serialized = updated.bulletin.serialize(&mut authority);
    assert_eq!(serialized.body_html, "<p>Updated HTML</p>");
    assert_eq!(serialized.body_text, "Updated text");
    assert_eq!(serialized.route_prefix, "MUK/CLI");
    let updated_snapshot = updated.bulletin.snapshot();
    let updated_json = bulletin_view_json(&updated_snapshot, "MUK/CLI");
    let keys = cache
        .ordered_handles()
        .iter()
        .map(|handle| handle.snapshot().id)
        .collect::<Vec<_>>();
    let trace = format!(
        "TRACE [\"bulletin-model-cache\",{{\"created\":{created_json},\"updated\":{updated_json},\"wasCreated\":{},\"updateCreated\":{},\"sameHandle\":{same_handle},\"creationHandoff\":true,\"preparedOriginal\":{notification_json},\"keys\":{},\"serialized\":{}}}]",
        created.was_created,
        updated.was_created,
        json_strings(&keys),
        serialized_json(&serialized),
    );
    println!("{trace}");
}

#[test]
fn normalization_matches_all_actual_title_priority_suppression_and_alias_cases() {
    let cases = [
        (
            "MUK/CLI - Alert - Vessel delayed",
            "Fixture",
            "Vessel delayed",
            WsfBulletinLevel::High,
            true,
            "MUK/CLI",
            "Fixture",
        ),
        (
            "Ferry Riders Opinion Group",
            "Fixture",
            "Ferry Riders Opinion Group",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "The ferry is running very late",
            "Fixture",
            "The ferry is running very late",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "Extreme low tide cancellation",
            "Fixture",
            "Extreme low tide cancellation",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "Customer survey",
            "Fixture",
            "Customer survey",
            WsfBulletinLevel::Low,
            false,
            "All",
            "Fixture",
        ),
        (
            "Parking notice",
            "Fixture",
            "Parking notice",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "parking notice",
            "Fixture",
            "parking notice",
            WsfBulletinLevel::Info,
            false,
            "All",
            "Fixture",
        ),
        (
            "Restroom outage",
            "Fixture",
            "Restroom outage",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "restroom outage",
            "Fixture",
            "restroom outage",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "Restoom outage",
            "Fixture",
            "Restoom outage",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "restoom outage",
            "Fixture",
            "restoom outage",
            WsfBulletinLevel::Info,
            false,
            "All",
            "Fixture",
        ),
        (
            "MUK/Unknown/CLI - Alert - Service change",
            "Fixture",
            "Service change",
            WsfBulletinLevel::High,
            false,
            "MUK/CLI",
            "Fixture",
        ),
        (
            "MUK / CLI - Alert - Service change",
            "Fixture",
            "MUK / CLI - Alert - Service change",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "MUK/CLI - Service-Closures - Fixture",
            "",
            "Closures - Fixture",
            WsfBulletinLevel::High,
            false,
            "MUK/CLI",
            "Fixture & details",
        ),
        (
            "Ferry Riders. Opinion Group",
            "Fixture",
            "Ferry Riders. Opinion Group",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "running\rlate",
            "Fixture",
            "running\rlate",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "running\u{2028}late",
            "Fixture",
            "running\u{2028}late",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "running\u{2029}late",
            "Fixture",
            "running\u{2029}late",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "running late",
            "Fixture",
            "running late",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "cancellation antidal",
            "Fixture",
            "cancellation antidal",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "cancellation low tidepool",
            "Fixture",
            "cancellation low tidepool",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
        (
            "cancellation high tidepool",
            "Fixture",
            "cancellation high tidepool",
            WsfBulletinLevel::High,
            false,
            "All",
            "Fixture",
        ),
        (
            "cancellation stide",
            "Fixture",
            "cancellation stide",
            WsfBulletinLevel::High,
            true,
            "All",
            "Fixture",
        ),
    ];
    let mut observed = Vec::new();
    // compare every row from the actual four-line Node oracle
    for (title, body_text, expected_title, level, suppressed, prefix, expected_body) in cases {
        let mut input = source_input();
        input.title = title.to_owned();
        input.body_text = Some(body_text.to_owned());
        let mut authority = Authority::default();
        let normalized = normalize_input(&input, &mut authority).expect("case normalizes");
        assert_eq!(normalized.title, expected_title, "{title}");
        assert_eq!(normalized.level, level, "{title}");
        assert_eq!(normalized.ignore_all, suppressed, "{title}");
        let observed_prefix = route_prefix(title, &mut authority);
        assert_eq!(observed_prefix, prefix, "{title}");
        assert_eq!(normalized.body_text, expected_body, "{title}");
        observed.push(format!(
            "[{},{},{},{},{}]",
            json_string(&normalized.title),
            json_string(level_text(normalized.level)),
            normalized.ignore_all,
            json_string(&observed_prefix),
            json_string(&normalized.body_text),
        ));
    }
    let trace = format!(
        "TRACE [\"bulletin-normalization\",[{}]]",
        observed.join(",")
    );
    println!("{trace}");
}

#[test]
fn creation_guards_skip_alias_lookup_and_empty_abbreviations_match_boolean_filter() {
    let cases = [
        (
            "MUK/CLI - Customer survey",
            1_795_550_410.0,
            WsfBulletinNotificationSkip::NonHighPriority,
        ),
        (
            "MUK/CLI - Ferry Riders Opinion Group",
            1_795_550_410.0,
            WsfBulletinNotificationSkip::AppManaged,
        ),
        (
            "MUK/CLI - Old service alert",
            1_795_550_399.0,
            WsfBulletinNotificationSkip::Old,
        ),
    ];
    // every early source guard returns before route-prefix alias resolution
    for (title, date, expected) in cases {
        let mut cache = WsfBulletinCache::default();
        let mut authority = Authority::default();
        let mut input = source_input();
        input.title = title.to_owned();
        input.date = date;
        input.body_text = Some("Fixture".to_owned());
        let update = cache
            .get_or_update(&input, &mut authority)
            .expect("guard fixture normalizes");
        let preparation = update
            .creation_notification
            .expect("new model transfers notification custody")
            .prepare(1_795_550_400.0, &mut authority)
            .expect("finite guard clocks are valid");
        assert_eq!(
            preparation,
            WsfBulletinCreationPreparation::Skipped(expected)
        );
        assert!(authority.alias_calls.is_empty());
    }

    let mut authority = Authority::default();
    assert_eq!(
        route_prefix("MUK/empty/CLI - Fixture", &mut authority),
        "MUK/CLI"
    );
}

#[test]
fn url_normalization_delegates_only_truthy_known_terminal_urls_to_reviewed_authority() {
    let cases = [
        (
            "14",
            Some("/14/alerts?x=1#note"),
            Some("/mukilteo/alerts?x=1#note"),
        ),
        (
            "14",
            Some("14/alerts"),
            Some("https://ferry.fyi/mukilteo/alerts"),
        ),
        (
            "14",
            Some("//ferry.fyi/14/alerts"),
            Some("https://ferry.fyi/mukilteo/alerts"),
        ),
        (
            "14",
            Some("https://dev.ferry.fyi/14/alerts"),
            Some("https://dev.ferry.fyi/mukilteo/alerts"),
        ),
        (
            "14",
            Some("https://howmanyboats.today/14/alerts"),
            Some("https://howmanyboats.today/14/alerts"),
        ),
        (
            "14",
            Some("https://fixture.invalid/14/alerts"),
            Some("https://fixture.invalid/14/alerts"),
        ),
        ("14", Some("/14/not-alerts"), Some("/14/not-alerts")),
        ("14", Some("http://["), Some("http://[")),
        ("14", Some(""), Some("")),
        ("99", Some("/99/alerts"), Some("/99/alerts")),
        ("14", None, None),
    ];
    let mut observed = Vec::new();
    // preserve every URL result emitted by the actual source oracle
    for (terminal_id, url, expected) in cases {
        let mut input = source_input();
        input.terminal_id = terminal_id.to_owned();
        input.url = url.map(str::to_owned);
        let mut authority = Authority::default();
        let normalized = normalize_url(&input, &mut authority);
        assert_eq!(normalized.as_deref(), expected, "{terminal_id}:{url:?}");
        observed.push(normalized.as_deref().map_or("null".to_owned(), json_string));
        assert_eq!(authority.slug_calls, [terminal_id]);
        let expected_parse_calls =
            usize::from(terminal_id == "14" && url.is_some_and(|value| !value.is_empty()));
        assert_eq!(authority.parse_calls.len(), expected_parse_calls);
    }
    let trace = format!(
        "TRACE [\"bulletin-url-normalization\",[{}]]",
        observed.join(",")
    );
    println!("{trace}");
}

#[test]
fn sort_matches_priority_newest_first_and_stable_ties() {
    let mut authority = Authority::default();
    let mut cache = WsfBulletinCache::default();
    let cases = [
        ("info-new", "parking info-new", 9.0),
        ("high-first", "high-first", 3.0),
        ("low", "survey low", 20.0),
        ("high-new", "high-new", 4.0),
        ("high-second", "high-second", 3.0),
        ("info-old", "parking info-old", 2.0),
    ];
    let mut labels = HashMap::new();
    let mut handles = Vec::new();
    // publish unique raw titles whose source normalization supplies every level
    for (label, title, date) in cases {
        let mut input = source_input();
        input.title = title.to_owned();
        input.date = date;
        input.body_text = Some("Fixture".to_owned());
        let update = cache
            .get_or_update(&input, &mut authority)
            .expect("sort fixture normalizes");
        labels.insert(update.bulletin.snapshot().id, label);
        handles.push(update.bulletin);
    }
    sort_wsf_bulletins(&mut handles);
    let ordered: Vec<_> = handles
        .iter()
        .map(|handle| labels[&handle.snapshot().id])
        .collect();
    assert_eq!(
        ordered,
        [
            "high-new",
            "high-first",
            "high-second",
            "info-new",
            "info-old",
            "low",
        ]
    );
    let ordered = ordered.into_iter().map(str::to_owned).collect::<Vec<_>>();
    let trace = format!("TRACE [\"bulletin-sort\",{}]", json_strings(&ordered));
    println!("{trace}");
}

#[test]
fn serialization_omits_empty_url_and_reads_current_route_aliases() {
    let mut authority = Authority::default();
    let mut cache = WsfBulletinCache::default();
    let mut input = source_input();
    input.body_text = Some("Fixture".to_owned());
    input.url = Some(String::new());
    let update = cache
        .get_or_update(&input, &mut authority)
        .expect("fixture normalizes");
    authority.alias_calls.clear();

    let publication = update.bulletin.publication();
    let route_prefix = publication.public_route_prefix(&mut authority);
    assert_eq!(route_prefix, "MUK/CLI");
    assert!(Rc::ptr_eq(&publication, &update.bulletin.publication()));
    let serialized = update.bulletin.serialize(&mut authority);
    let seed = serialize_wsf_bulletin_input(&input, &mut authority)
        .expect("bundled input uses the same normalization owner");

    assert_eq!(serialized.route_prefix, "MUK/CLI");
    assert_eq!(serialized.url, None);
    assert_eq!(seed, serialized);
    assert_eq!(
        authority.alias_calls,
        ["MUK", "CLI", "MUK", "CLI", "MUK", "CLI"]
    );
    cache.purge();
    assert!(cache.ordered_handles().is_empty());
}

#[test]
fn conversion_failure_does_not_publish_partial_cache_state() {
    let mut authority = Authority::default();
    let mut cache = WsfBulletinCache::default();
    let mut input = source_input();
    input.body_html = "broken".to_owned();

    let result = cache.get_or_update(&input, &mut authority);

    assert_eq!(
        result.err(),
        Some(WsfBulletinCacheError::HtmlToText("convert"))
    );
    assert!(cache.ordered_handles().is_empty());
    assert!(
        cache
            .get("14-1795550410-MUK/CLI - Alert - Terminal closure")
            .is_none()
    );
}

#[test]
fn javascript_number_text_is_used_for_special_cache_indices() {
    let mut authority = Authority::default();
    let mut cache = WsfBulletinCache::default();
    let mut input = source_input();
    input.date = f64::NAN;
    input.body_text = Some("Fixture".to_owned());

    let update = cache
        .get_or_update(&input, &mut authority)
        .expect("javascript NaN string is representable");

    assert_eq!(
        update.bulletin.snapshot().id,
        "14-NaN-MUK/CLI - Alert - Terminal closure"
    );
}
