use std::collections::BTreeMap;

use super::*;
use crate::{
    jobs::{
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
    persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    ssr::{
        document_cache::HostProfile,
        route_match::ROUTES,
        snapshot_home::{HomeSelectedAd, HomeSnapshotInput, produce_home_snapshot},
        snapshot_home_loader::HomeCollectionRead,
        snapshot_live_home_directory::capture_live_home_directory,
    },
};

/// Borrow only current public fields from the actual held SQL/service result.
#[test]
fn borrows_sql_owned_notice_fields_and_indexing_without_clones() {
    let content = fixture_content_from_sql_owner();
    let first_body = content.announcements[0].body.as_ptr();
    let maintenance = content.maintenance.message.as_ptr();
    content.with_notices(|notices| {
        assert_eq!(
            notices
                .announcements
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(notices.announcements[0].body.as_ptr(), first_body);
        assert_eq!(notices.maintenance_message.as_ptr(), maintenance);
        assert!(notices.maintenance_enabled);
    });
    content.with_public_value(|value| {
        assert!(!value.leaderboard_indexing_enabled);
        assert_eq!(value.notices.announcements[0].body.as_ptr(), first_body);
        assert_eq!(value.notices.maintenance_message.as_ptr(), maintenance);
    });
}

/// Keep the actual SQL content result owned beside the frozen live terminal collection.
#[test]
fn actual_home_collection_owns_content_without_json_or_self_references() {
    let content = fixture_content_from_sql_owner();
    let first_body = content.announcements[0].body.as_ptr();
    let cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let directory = capture_live_home_directory(&cache, &BTreeMap::new(), content);
    let json = directory
        .with_public_values(|values| {
            assert!(values.terminals.is_empty());
            assert_eq!(values.notices.announcements[0].body.as_ptr(), first_body);
            let route = ROUTES
                .iter()
                .find(|route| route.id == "home")
                .expect("home route");
            produce_home_snapshot(
                route,
                HostProfile::FerryFyi,
                1_775_000_000_000,
                HomeSnapshotInput {
                    ad: HomeSelectedAd {
                        creative: None,
                        placement_key: "home",
                    },
                    leaderboards_enabled: true,
                    notices: values.notices,
                    terminals: values.terminals,
                },
            )
            .expect("canonical validated home")
            .into_snapshot_json()
        })
        .expect("actual collection projection");
    let json = std::str::from_utf8(&json).expect("snapshot UTF-8");
    assert!(json.contains(r#""announcements":[{"body":"Body B","id":"b","title":"Newest"},{"body":"Body A","id":"a","title":"Older"}]"#));
    assert!(json.contains(r#""maintenance":{"enabled":true,"message":"Existing control"}"#));
    assert!(!json.contains("crawlerPolicy"));
    assert!(!json.contains("leaderboardSharingEnabled"));
}
