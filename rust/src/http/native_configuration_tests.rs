use super::*;
use std::fmt::Write;

const CONTRACT_SOURCE: &str = include_str!("../../../shared/lib/leaderboardAutomaticContracts.ts");
const GENERATED_POLICY: &str = include_str!("../contract/generated_native_checkin_policy.rs");
const NODE_ORACLE: &str = include_str!("native_configuration_node_oracle.cjs");
const ORACLE_BEGIN: &str = "native configuration oracle begin";
const ORACLE_END: &str = "native configuration oracle end";
const BASE_HASH: &str = "c888d2c514e598433ccdc43731a71e88664ef6fe89668a6b7a5a57e26dd21e85";
const UNICODE_HASH: &str = "e014def1f87323198c67404915953297e67d93288e3f5553a570003b7177ceac";
const BOUNDARY_HASH: &str = "50f3135997755914d05496257bbde27ae8672467990f5e84a4aa4746e77f4f2d";
const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const LONE_HIGH: &[u16] = &[0xd800];

#[derive(Clone, Copy)]
enum Case {
    Valid,
    ReversedTop,
    DefaultPort,
    Unicode,
    Boundary,
    NonObject,
    ExtraTop,
    MissingTop,
    WrongSchema,
    ZeroGeneration,
    UppercaseHash,
    MismatchedHash,
    UnsafeGeneratedAt,
    DetectorType,
    ExtraDetector,
    WrongRetention,
    ZeroFleetAge,
    FutureAboveUint32,
    ZeroAccuracy,
    ZeroPending,
    HttpEndpoint,
    EndpointQuery,
    SplitOrigin,
    EndpointCredentials,
    WrongExpectedOrigin,
    PathExpectedOrigin,
    HttpExpectedOrigin,
    EmptyRegions,
    MissingRegionField,
    MixedGeneration,
    LatitudeHigh,
    LatitudeFraction,
    LongitudeLow,
    ZeroRadius,
    EmptyTerminal,
    ControlTerminal,
    SurrogateTerminal,
    OversizedTerminal,
    DuplicateTerminal,
    ReversedRegions,
    WrongUtf8Order,
    DigestFailure,
}

struct FixturePorts {
    digest_failure: bool,
}

impl FixturePorts {
    /// Construct one normalized parsed URL fixture.
    fn url(
        protocol: &str,
        origin: &str,
        pathname: &str,
        search: &str,
        hash: &str,
        username: &str,
        password: &str,
    ) -> ParsedNativeConfigurationUrl {
        ParsedNativeConfigurationUrl {
            protocol: protocol.into(),
            origin: origin.into(),
            pathname: pathname.into(),
            search: search.into(),
            hash: hash.into(),
            username: username.into(),
            password: password.into(),
        }
    }
}

impl NativeConfigurationPorts for FixturePorts {
    type DigestError = ();

    /// Project only explicit WHATWG results used by the closed fixture set.
    fn parse_url(&self, input: &str) -> Option<ParsedNativeConfigurationUrl> {
        let endpoint = |path: &str| Self::url("https:", "https://ferry.fyi", path, "", "", "", "");
        // every row is an explicit parser result, never a substitute URL parser
        Some(match input {
            "https://ferry.fyi" | "https://ferry.fyi:443" => endpoint("/"),
            "https://ferry.fyi/api/leaderboards/native/candidates" => {
                endpoint("/api/leaderboards/native/candidates")
            }
            "https://ferry.fyi/api/leaderboards/native/config" => {
                endpoint("/api/leaderboards/native/config")
            }
            "https://ferry.fyi/api/leaderboards/native/enrollment" => {
                endpoint("/api/leaderboards/native/enrollment")
            }
            "https://ferry.fyi/api/leaderboards/native/status" => {
                endpoint("/api/leaderboards/native/status")
            }
            "https://ferry.fyi:443/api/leaderboards/native/candidates" => {
                endpoint("/api/leaderboards/native/candidates")
            }
            "https://ferry.fyi:443/api/leaderboards/native/config" => {
                endpoint("/api/leaderboards/native/config")
            }
            "https://ferry.fyi:443/api/leaderboards/native/enrollment" => {
                endpoint("/api/leaderboards/native/enrollment")
            }
            "https://ferry.fyi:443/api/leaderboards/native/status" => {
                endpoint("/api/leaderboards/native/status")
            }
            "http://ferry.fyi/api/leaderboards/native/config" => Self::url(
                "http:",
                "http://ferry.fyi",
                "/api/leaderboards/native/config",
                "",
                "",
                "",
                "",
            ),
            "https://ferry.fyi/api/leaderboards/native/config?debug=1" => Self::url(
                "https:",
                "https://ferry.fyi",
                "/api/leaderboards/native/config",
                "?debug=1",
                "",
                "",
                "",
            ),
            "https://example.com/api/leaderboards/native/status" => Self::url(
                "https:",
                "https://example.com",
                "/api/leaderboards/native/status",
                "",
                "",
                "",
                "",
            ),
            "https://user:pass@ferry.fyi/api/leaderboards/native/config" => Self::url(
                "https:",
                "https://ferry.fyi",
                "/api/leaderboards/native/config",
                "",
                "",
                "user",
                "pass",
            ),
            "https://example.com" => {
                Self::url("https:", "https://example.com", "/", "", "", "", "")
            }
            "https://ferry.fyi/untrusted-path" => Self::url(
                "https:",
                "https://ferry.fyi",
                "/untrusted-path",
                "",
                "",
                "",
                "",
            ),
            "http://ferry.fyi" => Self::url("http:", "http://ferry.fyi", "/", "", "", "", ""),
            _ => return None,
        })
    }

    /// Return only reviewed real SHA-256 known-answer vectors for canonical bytes.
    fn sha256(&self, input: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        // an explicit failure proves configuration cannot bypass a missing digest adapter
        if self.digest_failure {
            return Err(());
        }
        let base = br#"[{"latitudeE7":473000000,"longitudeE7":-1225000000,"radiusMillimeters":304800,"terminalId":"1"},{"latitudeE7":473000000,"longitudeE7":-1225000000,"radiusMillimeters":304800,"terminalId":"2"}]"#;
        let unicode = "[{\"latitudeE7\":473000000,\"longitudeE7\":-1225000000,\"radiusMillimeters\":304800,\"terminalId\":\"é\"},{\"latitudeE7\":473000000,\"longitudeE7\":-1225000000,\"radiusMillimeters\":304800,\"terminalId\":\"🚀\"}]".as_bytes();
        let boundary = br#"[{"latitudeE7":0,"longitudeE7":0,"radiusMillimeters":1,"terminalId":"a\""},{"latitudeE7":900000000,"longitudeE7":1800000000,"radiusMillimeters":4294967295,"terminalId":"b\\"}]"#;
        let digest = match input {
            value if value == base => BASE_HASH,
            value if value == unicode => UNICODE_HASH,
            value if value == boundary => BOUNDARY_HASH,
            _ => return Err(()),
        };
        Ok(decode_digest(digest))
    }
}

/// Decode one test-only reviewed hexadecimal digest vector.
fn decode_digest(value: &str) -> [u8; 32] {
    let mut output = [0_u8; 32];
    // decode every fixed pair through the production nibble validator
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        output[index] = (hex_nibble(pair[0]).unwrap() << 4) | hex_nibble(pair[1]).unwrap();
    }
    output
}

/// Construct one UTF-8 string value.
const fn text(value: &'static str) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::String(NativeConfigurationString::Utf8(value))
}

/// Construct one raw UTF-16 string value.
const fn utf16(value: &'static [u16]) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::String(NativeConfigurationString::Utf16(value))
}

/// Construct one numeric value.
const fn numeric(value: f64) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::Number(value)
}

/// Construct one named decoded field.
const fn field<'a>(
    key: &'a str,
    value: NativeConfigurationValue<'a>,
) -> NativeConfigurationField<'a> {
    NativeConfigurationField { key, value }
}

/// Replace one fixture field while retaining its original order.
fn replace(
    fields: &mut [NativeConfigurationField<'static>],
    key: &str,
    value: NativeConfigurationValue<'static>,
) {
    let target = fields
        .iter_mut()
        .find(|field| field.key == key)
        .expect("fixture key remains present");
    target.value = value;
}

/// Build one exact terminal region object.
fn region_fields(id: &'static str) -> Vec<NativeConfigurationField<'static>> {
    vec![
        field("configGeneration", numeric(7.0)),
        field("latitudeE7", numeric(473_000_000.0)),
        field("longitudeE7", numeric(-1_225_000_000.0)),
        field("radiusMillimeters", numeric(304_800.0)),
        field("terminalId", text(id)),
    ]
}

/// Encode one admitted configuration without exposing borrowed fixture addresses.
fn configuration_token(config: Option<AutomaticNativeConfiguration<'_>>) -> String {
    // invalid parses expose no partially validated configuration fields
    let Some(config) = config else {
        return "invalid".into();
    };
    let mut regions = String::new();
    // retain exact region order and geometry in the cross-language token
    for (index, region) in config.regions.iter().enumerate() {
        // delimit each region after the first
        if index > 0 {
            regions.push('|');
        }
        for byte in region.terminal_id.as_bytes() {
            write!(&mut regions, "{byte:02x}").unwrap();
        }
        write!(
            &mut regions,
            ":{}:{}:{}",
            region.latitude_e7, region.longitude_e7, region.radius_millimeters
        )
        .unwrap();
    }
    format!(
        "valid;generation={};hash={};detectors={}:{};parameters={}:{}:{}:{}:{};regions={};schema={};policy={};time={}:{};config-url={}",
        config.config_generation,
        config.content_hash,
        u8::from(config.detectors.terminal_enabled),
        u8::from(config.detectors.vessel_enabled),
        config.parameters.candidate_retention_ms,
        config.parameters.fleet_context_max_age_ms,
        config.parameters.future_tolerance_ms,
        config.parameters.max_location_accuracy_millimeters,
        config.parameters.max_pending_candidates,
        regions,
        config.schema_version,
        config.server_policy_generation,
        config.generated_at_ms,
        config.server_time_ms,
        config.urls.config,
    )
}

/// Construct and evaluate one exact decoded configuration mutation.
fn evaluate(case: Case) -> String {
    // nonobjects fail before any nested fixture is observed
    if matches!(case, Case::NonObject) {
        return configuration_token(parse_automatic_native_config_v1(
            &NativeConfigurationValue::Null,
            "https://ferry.fyi",
            &FixturePorts {
                digest_failure: false,
            },
        ));
    }

    let mut detector_fields = vec![
        field("terminalEnabled", NativeConfigurationValue::Boolean(true)),
        field("vesselEnabled", NativeConfigurationValue::Boolean(false)),
    ];
    let mut parameter_fields = vec![
        field("candidateRetentionMs", numeric(43_200_000.0)),
        field("fleetContextMaxAgeMs", numeric(120_000.0)),
        field("futureToleranceMs", numeric(30_000.0)),
        field("maxLocationAccuracyMillimeters", numeric(100_000.0)),
        field("maxPendingCandidates", numeric(24.0)),
    ];
    let mut url_fields = vec![
        field(
            "candidates",
            text("https://ferry.fyi/api/leaderboards/native/candidates"),
        ),
        field(
            "config",
            text("https://ferry.fyi/api/leaderboards/native/config"),
        ),
        field(
            "enrollment",
            text("https://ferry.fyi/api/leaderboards/native/enrollment"),
        ),
        field(
            "status",
            text("https://ferry.fyi/api/leaderboards/native/status"),
        ),
    ];
    let mut first = region_fields("1");
    let mut second = region_fields("2");
    let mut hash = BASE_HASH;
    let mut expected_origin = "https://ferry.fyi";
    let mut generation = 7.0;
    let mut generated_at = 1_720_000_000_000.0;
    let mut server_policy = 11.0;
    let mut server_time = 1_720_000_001_000.0;

    // mutate only the field owned by the selected differential case
    match case {
        Case::Valid | Case::ReversedTop | Case::NonObject | Case::DigestFailure => {}
        Case::DefaultPort => {
            expected_origin = "https://ferry.fyi:443";
            replace(
                &mut url_fields,
                "candidates",
                text("https://ferry.fyi:443/api/leaderboards/native/candidates"),
            );
            replace(
                &mut url_fields,
                "config",
                text("https://ferry.fyi:443/api/leaderboards/native/config"),
            );
            replace(
                &mut url_fields,
                "enrollment",
                text("https://ferry.fyi:443/api/leaderboards/native/enrollment"),
            );
            replace(
                &mut url_fields,
                "status",
                text("https://ferry.fyi:443/api/leaderboards/native/status"),
            );
        }
        Case::Unicode => {
            replace(&mut first, "terminalId", text("é"));
            replace(&mut second, "terminalId", text("🚀"));
            hash = UNICODE_HASH;
        }
        Case::Boundary => {
            generation = JAVASCRIPT_MAX_SAFE_INTEGER;
            generated_at = JAVASCRIPT_MAX_SAFE_INTEGER;
            server_policy = JAVASCRIPT_MAX_SAFE_INTEGER;
            server_time = JAVASCRIPT_MAX_SAFE_INTEGER;
            // every boundary region must retain the same maximum safe generation
            for fields in [&mut first, &mut second] {
                replace(fields, "configGeneration", numeric(generation));
            }
            replace(&mut first, "latitudeE7", numeric(-0.0));
            replace(&mut first, "longitudeE7", numeric(-0.0));
            replace(&mut first, "radiusMillimeters", numeric(1.0));
            replace(&mut first, "terminalId", text("a\""));
            replace(&mut second, "latitudeE7", numeric(900_000_000.0));
            replace(&mut second, "longitudeE7", numeric(1_800_000_000.0));
            replace(&mut second, "radiusMillimeters", numeric(UINT32_MAX));
            replace(&mut second, "terminalId", text("b\\"));
            hash = BOUNDARY_HASH;
        }
        Case::ExtraTop | Case::MissingTop => {}
        Case::WrongSchema => {}
        Case::ZeroGeneration => generation = 0.0,
        Case::UppercaseHash => {
            hash = "C888D2C514E598433CCDC43731A71E88664EF6FE89668A6B7A5A57E26DD21E85"
        }
        Case::MismatchedHash => hash = ZERO_HASH,
        Case::UnsafeGeneratedAt => generated_at = JAVASCRIPT_MAX_SAFE_INTEGER + 1.0,
        Case::DetectorType => replace(&mut detector_fields, "terminalEnabled", numeric(1.0)),
        Case::ExtraDetector => {
            detector_fields.push(field("private", NativeConfigurationValue::Null))
        }
        Case::WrongRetention => replace(
            &mut parameter_fields,
            "candidateRetentionMs",
            numeric(43_200_001.0),
        ),
        Case::ZeroFleetAge => replace(&mut parameter_fields, "fleetContextMaxAgeMs", numeric(0.0)),
        Case::FutureAboveUint32 => replace(
            &mut parameter_fields,
            "futureToleranceMs",
            numeric(UINT32_MAX + 1.0),
        ),
        Case::ZeroAccuracy => replace(
            &mut parameter_fields,
            "maxLocationAccuracyMillimeters",
            numeric(0.0),
        ),
        Case::ZeroPending => replace(&mut parameter_fields, "maxPendingCandidates", numeric(-0.0)),
        Case::HttpEndpoint => replace(
            &mut url_fields,
            "config",
            text("http://ferry.fyi/api/leaderboards/native/config"),
        ),
        Case::EndpointQuery => replace(
            &mut url_fields,
            "config",
            text("https://ferry.fyi/api/leaderboards/native/config?debug=1"),
        ),
        Case::SplitOrigin => replace(
            &mut url_fields,
            "status",
            text("https://example.com/api/leaderboards/native/status"),
        ),
        Case::EndpointCredentials => replace(
            &mut url_fields,
            "config",
            text("https://user:pass@ferry.fyi/api/leaderboards/native/config"),
        ),
        Case::WrongExpectedOrigin => expected_origin = "https://example.com",
        Case::PathExpectedOrigin => expected_origin = "https://ferry.fyi/untrusted-path",
        Case::HttpExpectedOrigin => expected_origin = "http://ferry.fyi",
        Case::EmptyRegions => {}
        Case::MissingRegionField => first.retain(|field| field.key != "radiusMillimeters"),
        Case::MixedGeneration => replace(&mut second, "configGeneration", numeric(8.0)),
        Case::LatitudeHigh => replace(&mut first, "latitudeE7", numeric(900_000_001.0)),
        Case::LatitudeFraction => replace(&mut first, "latitudeE7", numeric(1.5)),
        Case::LongitudeLow => replace(&mut first, "longitudeE7", numeric(-1_800_000_001.0)),
        Case::ZeroRadius => replace(&mut first, "radiusMillimeters", numeric(0.0)),
        Case::EmptyTerminal => replace(&mut first, "terminalId", text("")),
        Case::ControlTerminal => replace(&mut first, "terminalId", text("bad\nterminal")),
        Case::SurrogateTerminal => replace(&mut first, "terminalId", utf16(LONE_HIGH)),
        Case::OversizedTerminal => replace(
            &mut first,
            "terminalId",
            text(Box::leak("é".repeat(65).into_boxed_str())),
        ),
        Case::DuplicateTerminal => replace(&mut second, "terminalId", text("1")),
        Case::ReversedRegions => {}
        Case::WrongUtf8Order => {
            replace(&mut first, "terminalId", text("🚀"));
            replace(&mut second, "terminalId", text("é"));
        }
    }

    let detector_value = NativeConfigurationValue::Object(&detector_fields);
    let parameter_value = NativeConfigurationValue::Object(&parameter_fields);
    let url_value = NativeConfigurationValue::Object(&url_fields);
    let first_value = NativeConfigurationValue::Object(&first);
    let second_value = NativeConfigurationValue::Object(&second);
    let mut region_values = vec![first_value, second_value];
    // empty and reordered arrays exercise exact activation and canonical order rules
    match case {
        Case::EmptyRegions => region_values.clear(),
        Case::ReversedRegions => region_values.reverse(),
        _ => {}
    }
    let regions_value = NativeConfigurationValue::Array(&region_values);
    let schema_version = match case {
        Case::WrongSchema => 2.0,
        _ => 1.0,
    };
    let mut top = vec![
        field("configGeneration", numeric(generation)),
        field("contentHash", text(hash)),
        field("detectors", detector_value),
        field("generatedAtMs", numeric(generated_at)),
        field("parameters", parameter_value),
        field("regions", regions_value),
        field("schemaVersion", numeric(schema_version)),
        field("serverPolicyGeneration", numeric(server_policy)),
        field("serverTimeMs", numeric(server_time)),
        field("urls", url_value),
    ];
    // top-level key shape is independent of all nested object checks
    match case {
        Case::ReversedTop => top.reverse(),
        Case::ExtraTop => top.push(field("subject", text("auth0|private"))),
        Case::MissingTop => top.retain(|field| field.key != "serverTimeMs"),
        _ => {}
    }
    let value = NativeConfigurationValue::Object(&top);
    configuration_token(parse_automatic_native_config_v1(
        &value,
        expected_origin,
        &FixturePorts {
            digest_failure: matches!(case, Case::DigestFailure),
        },
    ))
}

/// Produce the closed cross-language case set in stable order.
fn oracle_lines() -> Vec<String> {
    [
        ("valid", Case::Valid),
        ("valid-reversed-top", Case::ReversedTop),
        ("valid-default-port", Case::DefaultPort),
        ("valid-unicode", Case::Unicode),
        ("valid-boundary", Case::Boundary),
        ("invalid-nonobject", Case::NonObject),
        ("invalid-extra-top", Case::ExtraTop),
        ("invalid-missing-top", Case::MissingTop),
        ("invalid-schema", Case::WrongSchema),
        ("invalid-zero-generation", Case::ZeroGeneration),
        ("invalid-uppercase-hash", Case::UppercaseHash),
        ("invalid-mismatched-hash", Case::MismatchedHash),
        ("invalid-unsafe-generated", Case::UnsafeGeneratedAt),
        ("invalid-detector-type", Case::DetectorType),
        ("invalid-extra-detector", Case::ExtraDetector),
        ("invalid-retention", Case::WrongRetention),
        ("invalid-zero-fleet-age", Case::ZeroFleetAge),
        ("invalid-future-u32", Case::FutureAboveUint32),
        ("invalid-zero-accuracy", Case::ZeroAccuracy),
        ("invalid-zero-pending", Case::ZeroPending),
        ("invalid-http-endpoint", Case::HttpEndpoint),
        ("invalid-endpoint-query", Case::EndpointQuery),
        ("invalid-split-origin", Case::SplitOrigin),
        ("invalid-endpoint-credentials", Case::EndpointCredentials),
        ("invalid-expected-origin", Case::WrongExpectedOrigin),
        ("invalid-expected-path", Case::PathExpectedOrigin),
        ("invalid-expected-http", Case::HttpExpectedOrigin),
        ("invalid-empty-regions", Case::EmptyRegions),
        ("invalid-missing-region", Case::MissingRegionField),
        ("invalid-mixed-generation", Case::MixedGeneration),
        ("invalid-latitude-high", Case::LatitudeHigh),
        ("invalid-latitude-fraction", Case::LatitudeFraction),
        ("invalid-longitude-low", Case::LongitudeLow),
        ("invalid-zero-radius", Case::ZeroRadius),
        ("invalid-empty-terminal", Case::EmptyTerminal),
        ("invalid-control-terminal", Case::ControlTerminal),
        ("invalid-surrogate-terminal", Case::SurrogateTerminal),
        ("invalid-oversized-terminal", Case::OversizedTerminal),
        ("invalid-duplicate-terminal", Case::DuplicateTerminal),
        ("invalid-reversed-regions", Case::ReversedRegions),
        ("invalid-utf8-order", Case::WrongUtf8Order),
        ("invalid-digest-port", Case::DigestFailure),
    ]
    .into_iter()
    .map(|(name, case)| format!("{name}={}", evaluate(case)))
    .collect()
}

/// Bind the implementation to current TypeScript and generated policy ownership.
#[test]
fn source_contract_preserves_configuration_semantics() {
    assert!(CONTRACT_SOURCE.contains("const parseAutomaticNativeConfigStructureV1 = ("));
    assert!(CONTRACT_SOURCE.contains("const SHA256_HEX_PATTERN = /^[a-f0-9]{64}$/u"));
    assert!(CONTRACT_SOURCE.contains("nativeOrigins.size !== 1"));
    assert!(CONTRACT_SOURCE.contains("compareUtf8(previousTerminalId, region.terminalId) >= 0"));
    assert!(CONTRACT_SOURCE.contains("hasValidAutomaticNativeConfigContentHashV1(config)"));
    assert!(
        GENERATED_POLICY.contains("AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS: u64 = 43_200_000")
    );
    assert!(NODE_ORACLE.contains("parseAutomaticNativeConfigV1"));
}

/// Prove canonical bytes and the cryptographic port boundary with known answers.
#[test]
fn canonical_region_bytes_match_reviewed_sha256_vectors() {
    assert!(evaluate(Case::Valid).starts_with("valid;"));
    assert!(evaluate(Case::Unicode).contains(UNICODE_HASH));
    assert!(evaluate(Case::Boundary).contains(BOUNDARY_HASH));
    assert_eq!(evaluate(Case::DigestFailure), "invalid");
}

/// Reject unknown shapes, unsafe endpoint origins and noncanonical terminal order.
#[test]
fn structure_fails_closed_before_activation() {
    assert!(
        parse_automatic_native_config_v1(
            &NativeConfigurationValue::Other,
            "https://ferry.fyi",
            &FixturePorts {
                digest_failure: false,
            },
        )
        .is_none()
    );
    // each independent unsafe shape must fail without a partial typed result
    for case in [
        Case::ExtraTop,
        Case::HttpEndpoint,
        Case::SplitOrigin,
        Case::MissingRegionField,
        Case::DuplicateTerminal,
        Case::WrongUtf8Order,
        Case::MismatchedHash,
    ] {
        assert_eq!(evaluate(case), "invalid");
    }
}

/// Validate sealed-publication URLs through the same path and origin predicates.
#[test]
fn durable_publication_requires_the_exact_trusted_origin() {
    let ports = FixturePorts {
        digest_failure: false,
    };
    let mut urls = AutomaticNativeEndpointUrls {
        candidates: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/candidates"),
        config: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/config"),
        enrollment: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/enrollment"),
        status: Cow::Borrowed("https://ferry.fyi/api/leaderboards/native/status"),
    };
    assert!(validate_native_publication_urls(&urls, "https://ferry.fyi", &ports).is_some());
    urls.status = Cow::Borrowed("https://other.invalid/api/leaderboards/native/status");
    assert!(validate_native_publication_urls(&urls, "https://ferry.fyi", &ports).is_none());
}

/// Emit vectors only for the closed no-network differential checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 42);
    // ordinary unit runs validate construction without writing protocol output
    if std::env::var_os("NATIVE_CONFIGURATION_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // emit each deterministic cross-language result exactly once
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
