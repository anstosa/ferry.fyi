//! Unified source graph for Rust-owned SSR admission and Node renderer composition.
//!
//! This graph selects only source-verified, dependency-free SSR owners. It does not launch a
//! renderer, read live services, or replace the retained Node renderer implementation.

pub mod admission;
pub mod canonical_resolver;
pub mod document_admission;
pub mod document_cache;
pub mod document_cache_fill;
pub mod document_render;
pub mod generated_renderer_data;
pub mod generated_snapshot_contract;
pub mod marker_document;
pub mod pacific_projection;
pub mod protocol;
pub mod query_policy;
pub mod refresh_window;
pub mod render_request;
pub mod route_match;
pub mod snapshot_camera_frames_projection;
pub mod snapshot_camera_frames_source;
pub mod snapshot_camera_route;
pub mod snapshot_camera_route_loader;
pub mod snapshot_camera_route_sources;
pub mod snapshot_directional_alert_documents;
pub mod snapshot_directional_alert_loader;
pub mod snapshot_directional_fare_document;
pub mod snapshot_directional_fare_loader;
pub mod snapshot_directional_fare_source;
pub mod snapshot_directional_schedule_document;
pub mod snapshot_directional_schedule_loader;
pub mod snapshot_directional_schedule_sources;
pub mod snapshot_fixed_loader;
pub mod snapshot_fixed_routes;
pub mod snapshot_generation;
pub mod snapshot_home;
pub mod snapshot_home_loader;
pub mod snapshot_identity;
#[expect(
    clippy::duplicate_mod,
    reason = "the standalone validator retains its pinned scalar module for existing checker roots"
)]
pub mod snapshot_json;
pub mod snapshot_leaderboard_document;
pub mod snapshot_leaderboard_loader;
pub mod snapshot_leaderboard_sources;
pub mod snapshot_notice_reads;
pub mod snapshot_pending_public_dispatch;
pub mod snapshot_pending_public_render;
pub mod snapshot_public_loader;
pub mod snapshot_route_map_document;
pub mod snapshot_route_map_loader;
pub mod snapshot_route_map_vessels;
pub mod snapshot_scalars;
pub mod snapshot_schedule_projection;
pub mod snapshot_terminal_details_document;
pub mod snapshot_terminal_details_loader;
pub mod snapshot_terminal_projection;
pub mod snapshot_today;
pub mod snapshot_today_document;
pub mod snapshot_today_loader;
pub mod supervisor;

#[cfg(test)]
mod generated_snapshot_binding_tests {
    use super::generated_snapshot_contract::{
        PublicSsrSourceOutcome, PublicSsrSourcesFor, PublicSsrUnavailableReason,
    };
    use super::route_match::{PublicSsrSourceKey, ROUTES};
    use crate::contract::generated_backend_operation_values::BACKEND_PUBLIC_SSR_ROUTE_MANIFEST;

    /// build one source's fixed unavailable outcome without data or physical effects
    fn unavailable<T, E, R>() -> PublicSsrSourceOutcome<T, E, R> {
        PublicSsrSourceOutcome::AuthoritativelyUnavailable {
            observed_at: "fixture".into(),
            source_updated_at: None,
            reason: PublicSsrUnavailableReason::SourceUnavailable,
        }
    }

    /// bind one actual routing source to its compiler-generated typed field
    fn set(sources: &mut PublicSsrSourcesFor, key: PublicSsrSourceKey) {
        match key {
            PublicSsrSourceKey::Ad => sources.ad = Some(unavailable()),
            PublicSsrSourceKey::Terminals => sources.terminals = Some(unavailable()),
            PublicSsrSourceKey::Features => sources.features = Some(unavailable()),
            PublicSsrSourceKey::Editorial => sources.editorial = Some(unavailable()),
            PublicSsrSourceKey::TicketGuidance => sources.ticket_guidance = Some(unavailable()),
            PublicSsrSourceKey::Notices => sources.notices = Some(unavailable()),
            PublicSsrSourceKey::Route => sources.route = Some(unavailable()),
            PublicSsrSourceKey::Schedule => sources.schedule = Some(unavailable()),
            PublicSsrSourceKey::NextSchedule => sources.next_schedule = Some(unavailable()),
            PublicSsrSourceKey::Wsf => sources.wsf = Some(unavailable()),
            PublicSsrSourceKey::Bulletins => sources.bulletins = Some(unavailable()),
            PublicSsrSourceKey::CameraFrames => sources.camera_frames = Some(unavailable()),
            PublicSsrSourceKey::Fares => sources.fares = Some(unavailable()),
            PublicSsrSourceKey::Vessels => sources.vessels = Some(unavailable()),
            PublicSsrSourceKey::AlertGuidance => sources.alert_guidance = Some(unavailable()),
            PublicSsrSourceKey::LeaderboardIndex => sources.leaderboard_index = Some(unavailable()),
            PublicSsrSourceKey::Leaderboard => sources.leaderboard = Some(unavailable()),
        }
    }

    /// prove every canonical route has an exact generated source-field binding
    #[test]
    fn typed_snapshot_source_membership_matches_every_actual_route() {
        let mut seen = 0;
        assert_eq!(ROUTES.len(), BACKEND_PUBLIC_SSR_ROUTE_MANIFEST.len());
        // compare the optimized runtime projection with the complete canonical manifest
        for (route, canonical) in ROUTES.iter().zip(BACKEND_PUBLIC_SSR_ROUTE_MANIFEST) {
            assert_eq!(route.id, canonical.id.as_str());
            assert_eq!(route.path, canonical.path);
            assert_eq!(route.allowed_query, canonical.allowed_query);
            assert_eq!(route.kind, canonical.kind);
            assert_eq!(route.indexability_policy, canonical.indexability_policy);
            assert_eq!(route.redirect_to, canonical.redirect_to);
            assert_eq!(route.required_sources, canonical.required_sources);
            assert_eq!(route.view, canonical.view);
            let mut sources = PublicSsrSourcesFor::default();
            assert_eq!(
                sources.has_exact_route_sources(route),
                route.required_sources.is_empty()
            );
            // populate each required field in the canonical source order
            for key in route.required_sources {
                set(&mut sources, *key);
            }
            assert!(sources.has_exact_route_sources(route), "{}", route.id);
            seen += 1;
        }
        assert_eq!(seen, 41);
    }
}
