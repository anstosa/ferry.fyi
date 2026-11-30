#[path = "generated_ota.rs"]
pub mod generated_ota;

use generated_ota::*;

// prove every closed wire enum round-trips exact canonical values only
#[test]
fn closed_literals_round_trip_exactly() {
    let channels = [
        (OtaChannel::Development, "development"),
        (OtaChannel::Staging, "staging"),
        (OtaChannel::Production, "production"),
    ];
    // verify every channel against both mappings
    for (channel, wire) in channels {
        assert_eq!(channel.as_str(), wire);
        assert_eq!(OtaChannel::from_wire(wire), Some(channel));
    }
    let platforms = [(OtaPlatform::Android, "android"), (OtaPlatform::Ios, "ios")];
    // verify every platform against both mappings
    for (platform, wire) in platforms {
        assert_eq!(platform.as_str(), wire);
        assert_eq!(OtaPlatform::from_wire(wire), Some(platform));
    }
    assert_eq!(OtaChannel::from_wire("Production"), None);
    assert_eq!(OtaPlatform::from_wire("web"), None);
}

// prove every generated environment key retains source order and spelling
#[test]
fn environment_keys_match_canonical_tuples() {
    assert_eq!(OTA_CHANNELS.len(), 3);
    assert_eq!(OTA_CHANNELS[0], OtaChannel::Development);
    assert_eq!(OTA_CHANNELS[2], OtaChannel::Production);
    assert_eq!(
        OTA_CLIENT_ENV_KEYS,
        &[
            OtaClientEnvKey::ViteOtaChannel,
            OtaClientEnvKey::ViteOtaManifestUrl,
        ]
    );
    assert_eq!(
        OTA_SERVER_ENV_KEYS,
        &["OTA_DEFAULT_CHANNEL", "OTA_RELEASES_BUCKET"]
    );
    assert_eq!(
        OTA_PUBLISH_ENV_KEYS,
        &["OTA_CHANNEL", "OTA_RELEASE_VERSION"]
    );
    assert_eq!(
        OTA_INFRA_ENV_KEYS,
        &["OTA_BUCKET_NAME", "OTA_DISTRIBUTION_DOMAIN"]
    );
}

// prove optional fields and union branches remain separately constructible
#[test]
fn update_wire_shapes_preserve_optionality_and_discriminants() {
    let request = OtaUpdateRequest {
        app_id: "fyi.ferry".to_owned(),
        custom_id: None,
        device_id: "device".to_owned(),
        is_emulator: false,
        is_prod: true,
        platform: OtaPlatform::Android,
        plugin_version: "7.0.0".to_owned(),
        version_build: "1".to_owned(),
        version_code: "1".to_owned(),
        version_name: OtaVersionName::Builtin,
        version_os: "16".to_owned(),
    };
    assert_eq!(request.custom_id, None);
    let available = OtaUpdateManifest::Available(OtaAvailableUpdate {
        checksum: "checksum".to_owned(),
        message: None,
        url: "https://updates.example/bundle.zip".to_owned(),
        version: OtaSemverVersion::from_wire("1.2.3").expect("valid semantic version"),
    });
    let no_update = OtaUpdateManifest::NoUpdate(OtaNoUpdate {
        error: OtaNoUpdateError::NoNewVersionAvailable,
        kind: OtaNoUpdateKind::UpToDate,
        message: "current".to_owned(),
    });
    assert!(matches!(available, OtaUpdateManifest::Available(_)));
    assert!(matches!(no_update, OtaUpdateManifest::NoUpdate(_)));
    assert_eq!(
        OtaNoUpdateError::NoNewVersionAvailable.as_str(),
        "no_new_version_available"
    );
    assert_eq!(OtaNoUpdateKind::UpToDate.as_str(), "up_to_date");
    assert_eq!(OtaNoUpdateError::from_wire("other"), None);
    assert_eq!(OtaNoUpdateKind::from_wire("UP_TO_DATE"), None);
}

// prove version wrappers cannot be created from invalid wire data
#[test]
fn version_wrappers_enforce_canonical_grammars() {
    // accept every representative native-version branch
    for valid in ["0.0", "1.2", "123.456"] {
        assert_eq!(
            OtaAppVersion::from_wire(valid).map(|version| version.as_str().to_owned()),
            Some(valid.to_owned())
        );
    }
    // reject malformed native versions
    for invalid in ["01.2", "1", "1.2.3", "1.-2", " 1.2"] {
        assert_eq!(OtaAppVersion::from_wire(invalid), None);
    }
    // accept plain, prerelease, build and combined semantic versions
    for valid in [
        "1.2.3",
        "01.002.0003",
        "1.2.3-beta.1",
        "1.2.3+build-1",
        "1.2.3-beta+build.1",
    ] {
        assert_eq!(
            OtaSemverVersion::from_wire(valid).map(|version| version.as_str().to_owned()),
            Some(valid.to_owned())
        );
    }
    // reject incomplete and unsupported semantic-version spellings
    for invalid in ["1.2", "1.2.3-", "1.2.3+", "1.2.3_beta", "v1.2.3"] {
        assert_eq!(OtaSemverVersion::from_wire(invalid), None);
    }
}

// prove Partial<Record> keeps each key independently optional
#[test]
fn client_environment_is_an_exact_partial_record() {
    let mut environment = OtaClientEnvironment::new();
    assert_eq!(environment.get(&OtaClientEnvKey::ViteOtaChannel), None);
    environment.insert(OtaClientEnvKey::ViteOtaChannel, None);
    assert_eq!(
        environment.get(&OtaClientEnvKey::ViteOtaChannel),
        Some(&None)
    );
    environment.insert(
        OtaClientEnvKey::ViteOtaManifestUrl,
        Some("https://updates.example/manifest".to_owned()),
    );
    assert_eq!(
        environment
            .get(&OtaClientEnvKey::ViteOtaManifestUrl)
            .and_then(Option::as_deref),
        Some("https://updates.example/manifest")
    );
}

// prove the canonical library pattern data is preserved without executing it
#[test]
fn app_version_pattern_source_matches_typescript() {
    assert_eq!(
        OTA_APP_VERSION_PATTERN_SOURCE,
        r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
    );
    assert_eq!(OTA_GENERATED_DATA_EXPORT_COUNT, 20);
}
