use super::*;
use crate::{
    api::{
        ordinary_admin_ads_configuration_mutation_application::tests as configuration_fixture,
        ordinary_admin_ads_report_share_mutation_application::tests as report_share_fixture,
    },
    contract::{WsfStatus, generated_admin::AdminConfirmationAction},
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// execute one composition case through existing leaf fixtures and a held output sink.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    body: AdminTypedConfirmationBody,
    configuration: &configuration_fixture::Effects,
    campaign: &report_share_fixture::Effects,
    output: &mut configuration_fixture::Sink,
) -> Result<Option<OrdinaryAdminAdsMutationHandoff<'static, ()>>, OrdinaryTerminalError<&'static str>>
{
    let authorizer = OwnerAuthorizer::new();
    let user = configuration_fixture::verified_user();
    let mut status = || STATUS;
    configuration_fixture::settle(execute_ordinary_admin_ads_mutation_composition_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminAdsMutationPorts {
            authorizer: &authorizer,
            user: &user,
            configuration,
            campaign,
            status: &mut status,
        },
        Freshness::default(),
        output,
    ))
}

/// PUT selects only the configuration family and ends through its existing sender.
#[test]
fn put_selects_configuration_once() {
    let configuration = configuration_fixture::Effects::new(true);
    let campaign = report_share_fixture::Effects::new(true);
    let mut output = configuration_fixture::Sink::default();
    let remaining = execute(
        configuration_fixture::parsed("PUT", "/api/admin/ads/global"),
        configuration_fixture::confirmed_body("ads:global", "adsEnabled"),
        &configuration,
        &campaign,
        &mut output,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        configuration.trace(),
        ["owner", "confirmation", "global:adsEnabled,action,target"]
    );
    assert!(campaign.trace().is_empty());
    assert_eq!(output.statuses(), [400]);
    assert_eq!(output.body_count(), 1);
}

/// POST hands campaign nonselection to share creation without replaying either leaf.
#[test]
fn post_selects_report_share_once() {
    let configuration = configuration_fixture::Effects::new(true);
    let campaign = report_share_fixture::Effects::new(true);
    let mut output = configuration_fixture::Sink::default();
    let remaining = execute(
        configuration_fixture::parsed(
            "POST",
            "/api/admin/ads/campaigns/00000000-0000-4000-8000-000000000002/shares",
        ),
        report_share_fixture::confirmed_body(
            AdminConfirmationAction::CreateAdReportShare,
            "ad-campaign:00000000-0000-4000-8000-000000000002:share",
        ),
        &configuration,
        &campaign,
        &mut output,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert!(configuration.trace().is_empty());
    assert_eq!(
        campaign.trace(),
        [
            "owner",
            "confirmation",
            "create:00000000-0000-4000-8000-000000000002"
        ]
    );
    assert_eq!(output.statuses(), [400]);
    assert_eq!(output.body_count(), 1);
}

/// an unrelated ads surface retains its exact sidecar without effects or output.
#[test]
fn unrelated_surface_retains_sidecar() {
    let configuration = configuration_fixture::Effects::new(true);
    let campaign = report_share_fixture::Effects::new(true);
    let mut output = configuration_fixture::Sink::default();
    let remaining = execute(
        configuration_fixture::parsed("POST", "/api/ads/exposures"),
        configuration_fixture::custody_body("public-ad"),
        &configuration,
        &campaign,
        &mut output,
    )
    .unwrap()
    .expect("unrelated ads surface lost its sidecar");
    assert!(remaining.body == configuration_fixture::custody_body("public-ad"));
    assert!(configuration.trace().is_empty());
    assert!(campaign.trace().is_empty());
    assert!(output.statuses().is_empty());
    assert_eq!(output.body_count(), 0);
}
