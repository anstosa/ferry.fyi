use super::*;
use AuthorityJson::{Array, Boolean, Null, Object, String as JString};
use std::{
    collections::VecDeque,
    future::ready,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Poll immediately settled synthetic provider responses.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture suspended"),
    }
}

/// Build decoded provider objects without a live parser.
fn obj(values: Vec<(&str, AuthorityJson)>) -> AuthorityJson {
    Object(
        values
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}
/// Build a source JSON string.
fn text(value: &str) -> AuthorityJson {
    JString(value.into())
}
/// Build a valid normalized subscription row.
fn subscription(id: &str) -> AuthorityJson {
    obj(vec![
        ("id", text(id)),
        ("product_id", text("monthly")),
        ("gives_access", Boolean(true)),
        ("auto_renewal_status", text("will_renew")),
    ])
}
/// Build one successful decoded page.
fn page(id: &str, next: AuthorityJson) -> AuthorityJson {
    obj(vec![
        ("items", Array(vec![subscription(id)])),
        ("next_page", next),
    ])
}

struct Response {
    status: u16,
    value: Result<AuthorityJson, &'static str>,
    trace: Arc<Mutex<Vec<String>>>,
}
impl RevenueCatListResponse for Response {
    type Error = &'static str;
    // exact header status before any body decoding
    fn status(&self) -> u16 {
        self.status
    }
    // track body demand only on the successful path
    fn json(self) -> impl Future<Output = Result<AuthorityJson, Self::Error>> + Send {
        self.trace.lock().unwrap().push("json".into());
        ready(self.value)
    }
}
struct Fixture {
    project: Option<String>,
    secrets: VecDeque<Option<String>>,
    responses: VecDeque<(u16, Result<AuthorityJson, &'static str>)>,
    urls: Vec<String>,
    trace: Arc<Mutex<Vec<String>>>,
    repeat: bool,
}
impl Default for Fixture {
    /// build one inert fixture with the source exact encoding edge cases
    fn default() -> Self {
        Self {
            project: Some(" \u{feff}project /é! ".into()),
            secrets: VecDeque::new(),
            responses: VecDeque::new(),
            urls: vec![],
            trace: Arc::new(Mutex::new(vec![])),
            repeat: false,
        }
    }
}
impl RevenueCatScalarRuntime for Fixture {
    type Error = &'static str;
    // only fixture payloads use primitive scalar values
    fn js_string(&mut self, value: Option<&AuthorityJson>) -> Result<String, Self::Error> {
        Ok(match value {
            Some(JString(value)) => value.clone(),
            None => "undefined".into(),
            Some(Null) => "null".into(),
            _ => panic!("unexpected fixture scalar"),
        })
    }
    // fixture rows contain no serialized dates
    fn date_parse_millis(&mut self, _: &str) -> Option<i64> {
        panic!("unexpected Date.parse")
    }
}
impl RevenueCatSubscriptionSource for Fixture {
    type Response = Response;
    // trace the once-per-operation project lookup
    fn project_id_value(&mut self) -> Option<String> {
        self.trace.lock().unwrap().push("project".into());
        self.project.clone()
    }
    // default synthetic secret is used only inside the held fixture
    fn secret_value(&mut self) -> Option<String> {
        self.trace.lock().unwrap().push("secret".into());
        self.secrets
            .pop_front()
            .unwrap_or(Some(" synthetic-fixture ".into()))
    }
    // verify fixed origin, request headers and timeout before returning the inert response
    fn fetch(
        &mut self,
        request: RevenueCatListRequest,
    ) -> impl Future<Output = Result<Response, Self::Error>> + Send {
        assert!(request.url.starts_with(REVENUECAT_ORIGIN));
        assert_eq!(request.method, "GET");
        assert_eq!(request.accept, "application/json");
        assert_eq!(request.timeout_millis, 10000);
        assert!(
            request
                .authorization
                .expose_for_transport()
                .starts_with("Bearer ")
        );
        assert!(!format!("{request:?}").contains(request.authorization.expose_for_transport()));
        self.trace.lock().unwrap().push("fetch".into());
        self.urls.push(request.url);
        let (status, value) = if self.repeat {
            (
                200,
                Ok(page("repeat", obj(vec![("starting_after", text("same"))]))),
            )
        } else {
            self.responses.pop_front().expect("unexpected page")
        };
        ready(Ok(Response {
            status,
            value,
            trace: self.trace.clone(),
        }))
    }
    // held WHATWG URL authority returns only the cursor, not a destination
    fn starting_after_from_url(&mut self, value: &str, base: &'static str) -> Option<String> {
        assert_eq!(base, REVENUECAT_ORIGIN);
        assert_eq!(
            value,
            "https://fixture.invalid/path?starting_after=from+url"
        );
        self.trace.lock().unwrap().push("cursor-url".into());
        Some("from url".into())
    }
}

#[test]
fn ordered_pages_encode_path_and_form_cursor_and_keep_duplicate_rows() {
    let mut fixture = Fixture {
        responses: VecDeque::from([
            (
                200,
                Ok(page(
                    "first",
                    obj(vec![("starting_after", text("cursor /é!~"))]),
                )),
            ),
            (
                200,
                Ok(page(
                    "first",
                    text("https://fixture.invalid/path?starting_after=from+url"),
                )),
            ),
            (200, Ok(page("last", Null))),
        ]),
        ..Default::default()
    };
    let rows = run(list_revenuecat_subscriptions(
        &mut fixture,
        "customer /é!",
        SupporterEnvironment::Sandbox,
    ))
    .unwrap();
    assert_eq!(
        rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["first", "first", "last"]
    );
    let prefix = "https://api.revenuecat.com/v2/projects/project%20%2F%C3%A9!/customers/customer%20%2F%C3%A9!/subscriptions?environment=sandbox&limit=100";
    assert_eq!(
        fixture.urls,
        [
            prefix.to_owned(),
            format!("{prefix}&starting_after=cursor+%2F%C3%A9%21%7E"),
            format!("{prefix}&starting_after=from+url")
        ]
    );
    assert_eq!(
        *fixture.trace.lock().unwrap(),
        [
            "project",
            "secret",
            "fetch",
            "json",
            "secret",
            "fetch",
            "json",
            "cursor-url",
            "secret",
            "fetch",
            "json"
        ]
    );
}

#[test]
fn later_404_or_falsy_json_discards_prior_rows_and_never_parses_404() {
    for (status, value, expected_json) in [
        (404, Err("unused body"), false),
        (200, Ok(Boolean(false)), true),
    ] {
        let mut fixture = Fixture {
            responses: VecDeque::from([
                (
                    200,
                    Ok(page("first", obj(vec![("starting_after", text("next"))]))),
                ),
                (status, value),
            ]),
            ..Default::default()
        };
        assert_eq!(
            run(list_revenuecat_subscriptions(
                &mut fixture,
                "customer",
                SupporterEnvironment::Production
            ))
            .unwrap(),
            vec![]
        );
        assert_eq!(
            fixture
                .trace
                .lock()
                .unwrap()
                .iter()
                .filter(|value| value.as_str() == "json")
                .count(),
            if expected_json { 2 } else { 1 }
        );
    }
}

#[test]
fn explicit_config_status_and_json_failures_preserve_source_boundaries() {
    let mut fixture = Fixture {
        project: Some(" \u{feff} ".into()),
        ..Default::default()
    };
    assert_eq!(
        run(list_revenuecat_subscriptions(
            &mut fixture,
            "customer",
            SupporterEnvironment::Production
        )),
        Err(RevenueCatListError::MissingProject)
    );
    assert_eq!(*fixture.trace.lock().unwrap(), ["project"]);
    let mut fixture = Fixture {
        secrets: VecDeque::from([Some("first".into()), None]),
        responses: VecDeque::from([(
            200,
            Ok(page("first", obj(vec![("starting_after", text("next"))]))),
        )]),
        ..Default::default()
    };
    assert_eq!(
        run(list_revenuecat_subscriptions(
            &mut fixture,
            "customer",
            SupporterEnvironment::Production
        )),
        Err(RevenueCatListError::MissingSecret { page: 1 })
    );
    assert_eq!(fixture.urls.len(), 1);
    let mut fixture = Fixture::default();
    fixture.responses.push_back((503, Err("unused body")));
    assert_eq!(
        run(list_revenuecat_subscriptions(
            &mut fixture,
            "customer",
            SupporterEnvironment::Production
        )),
        Err(RevenueCatListError::Status {
            page: 0,
            status: 503
        })
    );
    assert!(
        !fixture
            .trace
            .lock()
            .unwrap()
            .iter()
            .any(|value| value == "json")
    );
    let mut fixture = Fixture::default();
    fixture.responses.push_back((200, Err("json")));
    assert_eq!(
        run(list_revenuecat_subscriptions(
            &mut fixture,
            "customer",
            SupporterEnvironment::Production
        )),
        Err(RevenueCatListError::Json {
            page: 0,
            error: "json"
        })
    );
}

#[test]
fn identical_cursor_reaches_exact_source_page_cap_without_dedup() {
    let mut fixture = Fixture {
        repeat: true,
        ..Default::default()
    };
    let rows = run(list_revenuecat_subscriptions(
        &mut fixture,
        "customer",
        SupporterEnvironment::Production,
    ))
    .unwrap();
    assert_eq!(rows.len(), 100);
    assert_eq!(fixture.urls.len(), 100);
    assert!(
        fixture.urls[1..]
            .iter()
            .all(|url| url.ends_with("&starting_after=same"))
    );
}

#[test]
fn invalid_and_oversized_cursor_terminate_after_current_rows() {
    for next in [
        obj(vec![("starting_after", text(""))]),
        obj(vec![("starting_after", text(&"😀".repeat(257)))]),
        Array(vec![]),
    ] {
        let mut fixture = Fixture::default();
        fixture.responses.push_back((200, Ok(page("first", next))));
        assert_eq!(
            run(list_revenuecat_subscriptions(
                &mut fixture,
                "customer",
                SupporterEnvironment::Production
            ))
            .unwrap()
            .len(),
            1
        );
        assert_eq!(fixture.urls.len(), 1);
    }
}

/// emit actual candidate request URLs for exact source comparison
#[test]
fn actual_request_observations() {
    let mut fixture = Fixture {
        responses: VecDeque::from([
            (
                200,
                Ok(page(
                    "first",
                    obj(vec![("starting_after", text("cursor /é!~"))]),
                )),
            ),
            (
                200,
                Ok(page(
                    "first",
                    text("https://fixture.invalid/path?starting_after=from+url"),
                )),
            ),
            (200, Ok(page("last", Null))),
        ]),
        ..Default::default()
    };
    run(list_revenuecat_subscriptions(
        &mut fixture,
        "customer /é!",
        SupporterEnvironment::Sandbox,
    ))
    .unwrap();
    for url in fixture.urls {
        println!("REVENUECAT_LIST_URL\t{url}");
    }
}
