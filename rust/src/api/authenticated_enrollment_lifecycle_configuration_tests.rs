use super::*;

struct Parser(Option<ParsedEnrollmentIssueOrigin>);

impl EnrollmentIssueOriginParser for Parser {
    /// return only inert normalized fixture fields without actual URL or network effects
    fn parse_enrollment_issue_origin(
        &self,
        configured: &str,
    ) -> Option<ParsedEnrollmentIssueOrigin> {
        assert_eq!(configured, "configured-fixture");
        self.0.as_ref().map(|parsed| ParsedEnrollmentIssueOrigin {
            url: parsed.url.clone(),
            hostname: parsed.hostname.clone(),
        })
    }
}

/// construct one normalized origin fixture
fn origin(protocol: &str, host: &str, authority: &str) -> ParsedEnrollmentIssueOrigin {
    ParsedEnrollmentIssueOrigin {
        url: ParsedNativeConfigurationUrl {
            protocol: protocol.into(),
            origin: format!("{protocol}//{authority}"),
            pathname: "/".into(),
            search: String::new(),
            hash: String::new(),
            username: String::new(),
            password: String::new(),
        },
        hostname: host.into(),
    }
}

/// resolve one fixed runtime fixture with explicit production mode
fn resolve(
    parsed: Option<ParsedEnrollmentIssueOrigin>,
    production: bool,
    pepper: Option<&str>,
    token_overrides: EnrollmentTokenPolicyOverrides,
) -> Result<EnrollmentLifecycleIssueConfiguration, EnrollmentIssueConfigurationUnavailable> {
    EnrollmentIssueConfigurationAdapter {
        input: EnrollmentIssueConfigurationInput {
            base_url: Some("configured-fixture"),
            dedicated_pepper: pepper,
            production,
            token_overrides,
        },
        parser: &Parser(parsed),
    }
    .resolve_validated_issue_configuration()
}

const INERT_PEPPER: &str = "inert-fixture-value-not-a-live-secret";

/// preserve exact configured origin and four immutable endpoint paths
#[test]
fn resolves_trusted_https_origin_and_default_token_policy() {
    let config = resolve(
        Some(origin("https:", "fixture.invalid", "fixture.invalid:444")),
        true,
        Some(INERT_PEPPER),
        EnrollmentTokenPolicyOverrides::default(),
    )
    .unwrap();
    assert_eq!(
        config.token_policy.dependency_retention_ms(),
        7 * 24 * 60 * 60 * 1000
    );
    assert_eq!(
        config.urls.candidates,
        "https://fixture.invalid:444/api/leaderboards/native/candidates"
    );
    assert_eq!(
        config.urls.config,
        "https://fixture.invalid:444/api/leaderboards/native/config"
    );
    assert_eq!(
        config.urls.enrollment,
        "https://fixture.invalid:444/api/leaderboards/native/enrollment"
    );
    assert_eq!(
        config.urls.status,
        "https://fixture.invalid:444/api/leaderboards/native/status"
    );
}

/// retain the exact canonical local-debug host policy without opening network activity
#[test]
fn debug_local_http_never_applies_to_production_or_nonlocal_origins() {
    // retain only the canonical accepted normalized hostname values
    for host in ["localhost", "127.0.0.1"] {
        assert!(
            resolve(
                Some(origin("http:", host, &format!("{host}:4040"))),
                false,
                Some(INERT_PEPPER),
                EnrollmentTokenPolicyOverrides::default()
            )
            .is_ok()
        );
        assert!(
            resolve(
                Some(origin("http:", host, host)),
                true,
                Some(INERT_PEPPER),
                EnrollmentTokenPolicyOverrides::default()
            )
            .is_err()
        );
    }
    // WHATWG returns bracketed ipv6 hostname which the canonical literal list rejects
    for host in ["fixture.invalid", "localhost.fixture.invalid", "[::1]"] {
        assert!(
            resolve(
                Some(origin("http:", host, host)),
                false,
                Some(INERT_PEPPER),
                EnrollmentTokenPolicyOverrides::default()
            )
            .is_err()
        );
    }
    // deny a malformed parser projection whose origin does not match its hostname
    assert!(
        resolve(
            Some(origin("http:", "localhost", "fixture.invalid")),
            false,
            Some(INERT_PEPPER),
            EnrollmentTokenPolicyOverrides::default()
        )
        .is_err()
    );
}

/// fail closed on every configured URL component violation and missing runtime policy
#[test]
fn rejects_nonroot_credentials_query_fragment_and_invalid_policy() {
    // vary one normalized component at a time
    for component in ["username", "password", "pathname", "search", "hash"] {
        let mut parsed = origin("https:", "fixture.invalid", "fixture.invalid");
        match component {
            "username" => parsed.url.username = "fixture".into(),
            "password" => parsed.url.password = "fixture".into(),
            "pathname" => parsed.url.pathname = "/other".into(),
            "search" => parsed.url.search = "?other=1".into(),
            "hash" => parsed.url.hash = "#other".into(),
            _ => unreachable!(),
        }
        assert!(
            resolve(
                Some(parsed),
                true,
                Some(INERT_PEPPER),
                EnrollmentTokenPolicyOverrides::default()
            )
            .is_err()
        );
    }
    assert!(
        resolve(
            None,
            true,
            Some(INERT_PEPPER),
            EnrollmentTokenPolicyOverrides::default()
        )
        .is_err()
    );
    assert!(
        resolve(
            Some(origin("https:", "fixture.invalid", "fixture.invalid")),
            true,
            Some("short"),
            EnrollmentTokenPolicyOverrides::default()
        )
        .is_err()
    );
    assert!(
        resolve(
            Some(origin("https:", "fixture.invalid", "fixture.invalid")),
            true,
            None,
            EnrollmentTokenPolicyOverrides::default()
        )
        .is_err()
    );
    assert!(
        resolve(
            Some(origin("https:", "fixture.invalid", "fixture.invalid")),
            true,
            Some(INERT_PEPPER),
            EnrollmentTokenPolicyOverrides {
                token_ttl_ms: Some(0.0),
                ..EnrollmentTokenPolicyOverrides::default()
            }
        )
        .is_err()
    );
}
