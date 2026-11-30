//! Unified source-only application library for the reviewed API, scheduler and SSR owners.
//!
//! This source target joins actual HTTP handlers, all generated contracts, ownership and
//! business operations in one Rust module graph. Physical drivers, credentials, listeners,
//! provider transports, and scheduler admission remain external and unselected.

#![forbid(unsafe_code)]

#[path = "contract/source_graph.rs"]
pub mod contract;

#[path = "ssr/application_source_graph.rs"]
pub mod ssr;

pub use contract::generated_native_checkin_policy as native_checkin_policy;
pub use ssr::pacific_projection;

/// Convert live WSF text with the existing pinned, bounded native formatter.
pub fn format_public_wsf_html(
    html: &str,
    preserve_newlines: bool,
) -> Result<String, html_native_formatter::Error> {
    const LIMITS: html_native_formatter::Limits = html_native_formatter::Limits {
        lexer: html_native_lexer::Limits {
            input_bytes: 2 * 1024 * 1024,
            events: 150_000,
            attributes: 50_000,
            retained_bytes: 4 * 1024 * 1024,
        },
        postlexical: html_formatter_postlexical::Limits {
            stack: html_text_stack::Limits {
                tokens: 150_000,
                callbacks: 150_000,
                input_bytes: 4 * 1024 * 1024,
                open_tags: 1024,
                foreign_contexts: 256,
            },
            tree: html_formatter_home_tree::Limits {
                events: 150_000,
                nodes: 120_000,
                bytes: 4 * 1024 * 1024,
                attributes: 50_000,
                depth: 1024,
            },
        },
        document: html_nowrap_document::Limits {
            visits: 250_000,
            depth: 1024,
            layout: html_nowrap_layout::Limits {
                events: 250_000,
                input_bytes: 4 * 1024 * 1024,
                output_bytes: 2 * 1024 * 1024,
                depth: 1024,
            },
        },
    };
    let mode = if preserve_newlines {
        html_nowrap_layout::Mode::Snapshot
    } else {
        html_nowrap_layout::Mode::Collapse
    };
    html_native_formatter::format(html, mode, LIMITS)
}

// retain the reviewed document tree without selecting the html parser package
#[path = "../spikes/html_document_parse.rs"]
pub mod html_document_parse;

pub mod discovery;
pub use api::tickets;
pub use js_json_text;
pub use js_number_text;
pub use js_string_number;

pub mod http {
    pub mod ad_report_ingress;
    pub mod ad_report_terminal_application;
    pub mod admin_typed_confirmation;
    pub mod api_policy;
    pub mod application_auth;
    pub mod application_lifecycle_control;
    pub mod application_owner;
    pub mod application_revocation;
    pub mod background;
    pub mod body_decode_stream;
    pub mod body_policy;
    pub mod bounded_body_buffer;
    pub mod browser_application_document_sources;
    pub mod browser_document_runtime;
    pub mod browser_navigation;
    pub mod browser_navigation_wait;
    pub mod browser_ssr_admission;
    pub mod browser_ssr_response;
    pub mod buffered_response;
    pub mod buffered_response_writer;
    pub mod cache;
    pub mod camera_diagnostic_rate;
    pub mod coordinated_readiness;
    pub mod early_policy;
    pub mod framed_request_body;
    pub mod freshness;
    pub mod http_date;
    pub mod http_entity_digest;
    pub mod http_ingress_root_application;
    pub mod http_ingress_root_execution;
    pub mod http_security;
    pub mod ingress_body_error;
    pub mod ingress_body_handoff;
    pub mod ingress_dispatch;
    pub mod ingress_https_redirect;
    pub mod ingress_probe_handoff;
    pub mod ingress_request_body;
    pub mod ingress_webhook_handoff;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod js_safe_integer;
    pub mod lifecycle;
    pub mod native_access;
    pub mod native_authentication_service;
    pub mod native_candidate_receipt_identity;
    pub mod native_candidate_receipt_service;
    pub mod native_candidate_response;
    pub mod native_candidate_semantics;
    pub mod native_candidate_service_admission;
    pub mod native_config_service_output;
    pub mod native_config_service_reads;
    pub mod native_config_task_receipt;
    pub mod native_configuration;
    pub mod native_enrollment_crypto;
    pub mod native_gate_response_output;
    pub mod native_ingress_gate;
    pub mod native_locked_policy_view;
    pub mod native_policy_service_adapter;
    pub mod native_policy_status;
    pub mod native_read_response_output;
    pub mod native_revoke_service_adapter;
    pub mod native_terminal_application;
    pub mod native_terminal_candidate_proof_policy;
    pub mod native_terminal_candidate_proof_service;
    pub mod native_terminal_config_loader;
    pub mod native_terminal_config_sql_adapter;
    pub mod native_terminal_presence_lock_adapter;
    pub mod native_terminal_proof_effects;
    pub mod native_terminal_proof_write_sql_adapter;
    pub mod oauth_token_policy;
    pub mod oauth_verification;
    pub mod ordinary_body_error_application;
    pub mod ordinary_ingress_policy;
    mod ordinary_preflight_output;
    pub mod ordinary_request_body;
    pub mod paid_ingress;
    pub mod paid_rate_limits;
    pub mod paid_response;
    pub mod paid_terminal_application;
    pub mod probe_conditional;
    pub mod probe_web_ingress;
    pub mod probes;
    pub mod public_terminal_output;
    pub mod rate_limit;
    pub mod readiness;
    pub mod response_location;
    pub mod revenue_cat_signature;
    pub mod revenue_cat_webhook;
    pub mod revenuecat_response_output;
    pub mod revenuecat_route_bridge;
    pub mod revenuecat_webhook_envelope;
    pub mod router_options;
    pub mod static_asset;
    pub mod static_asset_lookup;
    pub mod static_asset_output;
    pub mod static_compression_policy;
    pub mod static_discovery_endpoints;
    pub mod static_dispatch;
    pub mod static_file_response;
    pub mod static_index_redirect;
    pub mod static_llms_policy;
    pub mod static_policy_documents;
    pub mod static_policy_output;
    pub mod static_policy_router;
    pub mod static_range;
    pub mod static_sitemap_policy;
    pub mod ticket_application_boundary;
    pub mod web_body_error_application;
    pub mod webhook_application;
}

pub mod jobs {
    pub mod forecast_historical_direct_selection;
    pub mod forecast_historical_estimator_held;
    pub mod forecast_historical_raw_estimate;
    pub mod forecast_historical_raw_estimator_input;
    pub mod forecast_snapshot_merge;
    pub mod wsf_route_static_authority;
    pub mod wsf_terminal_static_authority;
    pub use push_queue_submit::PushSendResult;
    pub mod ad_exposure_cleanup;
    pub mod ad_exposure_cleanup_async;
    pub mod admin_operation;
    pub mod admin_operation_acquisition;
    pub mod admin_operation_run;
    pub mod admitted_camera_line_detection_refresh;
    pub mod admitted_capacity_observation_retention;
    pub mod admitted_clear_wsf_memory_cache;
    pub mod admitted_demand_event_refresh;
    pub mod admitted_fare_catalog_refresh;
    pub mod admitted_google_routes_usage_export;
    pub mod admitted_leaderboard_rebuild;
    pub mod admitted_openai_camera_refresh;
    pub mod admitted_registry_dispatch;
    pub mod admitted_supporter_action_window_cleanup;
    pub mod admitted_supporter_reconcile_actual;
    pub mod admitted_tide_forecast_refresh;
    pub mod admitted_weather_forecast_refresh;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod alert_metadata_normalization;
    pub mod alert_subscription_rules;
    pub mod automatic_leaderboard_cleanup;
    pub mod backend_boot_registrations;
    pub mod camera_detection_projection;
    pub mod camera_frame_header_observation;
    pub mod camera_frame_status_tracker;
    pub mod camera_line_detection_command_adapter;
    pub mod camera_line_detection_refresh;
    pub mod camera_line_detection_transport;
    pub mod capacity_observation_retention;
    pub mod clear_wsf_memory_cache;
    pub mod current_scheduler_application_drive;
    pub mod current_scheduler_application_runtime;
    pub mod current_scheduler_clock;
    pub mod current_scheduler_direct_dispatch;
    pub mod current_scheduler_direct_jobs;
    pub mod current_scheduler_execution_queue;
    pub mod current_scheduler_job_sink;
    pub mod current_scheduler_owner_dispatch;
    pub mod current_scheduler_queue;
    pub mod current_scheduler_registrations;
    pub mod current_scheduler_startup;
    pub mod current_scheduler_timezones;
    pub mod current_scheduler_worker;
    pub mod demand_event_pg_prepared_port;
    pub mod demand_event_pg_provider_ports;
    pub mod demand_event_refresh;
    pub mod demand_event_serial_writer;
    pub mod fare_catalog_refresh;
    pub mod fare_request_warm;
    pub mod fill_timing_evaluation;
    pub mod forecast_backtest_audit;
    pub mod forecast_backtest_cli;
    pub mod forecast_backtest_cli_calendar;
    pub mod forecast_backtest_command;
    pub mod forecast_backtest_comparison;
    pub mod forecast_backtest_completion;
    pub mod forecast_backtest_estimator_adapter;
    pub mod forecast_backtest_history;
    pub mod forecast_backtest_invocation_streams;
    pub mod forecast_backtest_metrics;
    pub mod forecast_backtest_output;
    pub mod forecast_backtest_report;
    pub mod forecast_backtest_source_profile;
    pub mod forecast_backtest_sweep;
    pub mod forecast_candidate_telemetry;
    pub mod forecast_capacity_blend;
    pub mod forecast_capacity_reporting;
    pub mod forecast_coherence;
    pub mod forecast_demand_shock_adjustment;
    pub mod forecast_demand_shock_cohorts;
    pub mod forecast_demand_shock_history;
    pub mod forecast_demand_shock_signal;
    pub mod forecast_estimate_async_custody;
    pub mod forecast_estimate_refresh;
    pub mod forecast_exact_async_custody;
    pub mod forecast_exact_cache_identity;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod forecast_historical_candidate_composition;
    pub mod forecast_historical_candidates;
    pub mod forecast_historical_capacity_statistics;
    pub mod forecast_historical_factors;
    pub mod forecast_historical_numeric_pipeline;
    pub mod forecast_historical_sample_preparation;
    pub mod forecast_historical_sample_weight;
    pub mod forecast_historical_scheduled_pair;
    pub mod forecast_holiday_acquisition;
    pub mod forecast_holiday_provider_response;
    pub mod forecast_holiday_request_cache;
    pub mod forecast_holiday_years;
    pub mod forecast_live_crossing;
    pub mod forecast_local_calendar;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod forecast_operational_factors;
    pub mod forecast_pacific_calendar;
    pub mod forecast_peak_calibration;
    pub mod forecast_postgres_crossing;
    pub mod forecast_postgres_environment_adapter;
    pub mod forecast_postgres_environment_query;
    pub mod forecast_postgres_environment_rows;
    pub mod forecast_postgres_exact_admission;
    pub mod forecast_postgres_optional_rows;
    pub mod forecast_postgres_query;
    pub mod forecast_postgres_raw_custody;
    pub mod forecast_postgres_read_adapter;
    pub mod forecast_public_background_refresh;
    pub mod forecast_public_iso_syntax;
    pub mod forecast_public_named_zone;
    pub mod forecast_public_readiness;
    pub mod forecast_public_request;
    pub mod forecast_public_wait;
    pub mod forecast_schedule_coordinator;
    pub mod forecast_schedule_environment;
    pub mod forecast_schedule_environment_reads;
    pub mod forecast_schedule_held_slot;
    pub mod forecast_schedule_historical_slot;
    pub mod forecast_schedule_history_inputs;
    pub mod forecast_schedule_read_prepare;
    pub mod forecast_schedule_report_selection;
    pub mod forecast_schedule_slot_mode;
    pub mod forecast_slot_capacity_stage;
    pub mod forecast_slot_context;
    pub mod forecast_slot_estimate_contract;
    pub mod forecast_slot_finalization;
    pub mod forecast_slot_pipeline;
    pub mod forecast_source_demand_calendar;
    pub mod forecast_source_holiday_profile;
    pub mod forecast_source_profile;
    pub mod forecast_source_weight;
    pub mod forecast_v8_pow2;
    pub mod forecast_weather_capacity_adjustment;
    pub mod forecast_work_schedule_metadata;
    pub mod forecast_worker_held_batch;
    pub mod forecast_worker_holiday_reads;
    pub mod forecast_worker_input;
    pub mod forecast_worker_postgres_reads;
    pub mod forecast_worker_reading_batch;
    pub mod forecast_worker_route_reads;
    pub mod google_routes_usage_export;
    pub mod historical_observation_backfill;
    pub mod javascript_object_key_order;
    pub mod leaderboard_rebuild;
    pub mod leaderboard_vessel_snapshot_ingestion;
    pub mod leaderboard_vessel_snapshot_row;
    pub mod major_sports_refresh;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical string-number coercion"
    )]
    pub mod noaa_tide_provider;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod observability;
    pub mod open_meteo_weather;
    pub mod openai_camera_batch;
    pub mod openai_camera_frame;
    pub mod openai_camera_lane;
    pub mod openai_camera_refresh;
    pub mod openai_camera_round;
    pub mod openai_camera_run;
    pub mod openai_camera_scheduled_composition;
    pub mod openai_camera_scheduled_driver;
    pub mod openai_camera_scheduled_join;
    pub mod openai_camera_scheduled_worker;
    pub mod openai_camera_signature;
    pub mod openai_camera_tail;
    pub mod ownership;
    pub mod public_camera_frame_service;
    pub mod public_camera_line_detection_cache;
    pub mod public_schedule_historical_calendar;
    pub mod public_schedule_historical_postgres;
    pub mod public_schedule_historical_read;
    pub mod public_schedule_live_refresh;
    pub mod push_queue_submit;
    pub mod push_queue_submit_async;
    pub mod revenuecat_event_reconciliation;
    pub mod revenuecat_webhook_ingest;
    pub mod schedule;
    pub mod scheduler_background;
    pub mod scheduler_owner_control;
    pub mod school_break_refresh;
    pub mod supporter_entitlement_reconcile;
    pub mod supporter_provider_action_window_cleanup;
    pub mod supporter_provider_action_window_cleanup_async;
    pub mod supporter_recovery_scheduled_actual;
    pub mod tide_forecast_refresh;
    pub mod weather_adjustment_calculation;
    pub mod weather_forecast_refresh;
    pub mod wsf_admitted_bulletin_sql;
    pub mod wsf_admitted_exact_short;
    pub mod wsf_admitted_long_child;
    pub mod wsf_admitted_notifying_body;
    pub mod wsf_admitted_registry_dispatch;
    pub mod wsf_admitted_schedule_child;
    pub mod wsf_admitted_short_body;
    pub mod wsf_admitted_standalone_bodies;
    pub mod wsf_admitted_startup_children;
    pub mod wsf_bulletin_cache;
    pub mod wsf_bulletin_notification_task;
    pub mod wsf_bulletin_notifications;
    pub mod wsf_bulletin_terminal_adapter;
    pub mod wsf_camera_frame_model_source;
    pub mod wsf_camera_model_cache;
    pub mod wsf_camera_refresh;
    pub mod wsf_camera_refresh_async;
    pub mod wsf_camera_static_authority;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod wsf_cancellation_notifications;
    pub mod wsf_capacity_async_cache;
    pub mod wsf_capacity_group_async;
    pub mod wsf_capacity_projected_timing;
    pub mod wsf_capacity_provider;
    pub mod wsf_capacity_refresh;
    pub mod wsf_capacity_refresh_async;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod wsf_capacity_schedule_cache;
    pub mod wsf_capacity_transaction;
    pub mod wsf_corrected_departure;
    pub mod wsf_corrected_departure_async;
    pub mod wsf_corrected_departure_cache_sql;
    pub mod wsf_daily_refresh;
    pub mod wsf_delay_notifications;
    pub mod wsf_fare_adapter;
    pub mod wsf_fare_endpoint;
    pub mod wsf_fare_policy;
    pub mod wsf_fare_source;
    pub mod wsf_full_refresh;
    pub mod wsf_gps_delay;
    pub mod wsf_job_json_async_provider;
    pub mod wsf_job_json_provider;
    pub mod wsf_json_provider;
    pub mod wsf_json_shape;
    pub mod wsf_lifecycle_vessel_observation;
    pub mod wsf_long_metadata_parallel;
    pub mod wsf_long_refresh;
    pub mod wsf_long_refresh_async;
    pub mod wsf_metadata_json;
    pub mod wsf_normal_route_daily_actual;
    pub mod wsf_normal_route_vessels;
    pub mod wsf_notification_actor_composition;
    pub mod wsf_notification_async_queue_gateway;
    pub mod wsf_notification_cache_source;
    pub mod wsf_notification_dispatch;
    pub mod wsf_notification_model_directory;
    pub mod wsf_notification_recipients;
    pub mod wsf_notification_short_refresh_launch;
    pub mod wsf_notification_sql_recipients_port;
    pub mod wsf_notifying_refresh;
    pub mod wsf_owned_schedule_crossing;
    pub mod wsf_prepared_schedule_pool;
    pub mod wsf_public_schedule_cache;
    pub mod wsf_public_schedule_record;
    pub mod wsf_route_model_cache;
    pub mod wsf_route_refresh;
    pub mod wsf_route_refresh_async;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical number formatter"
    )]
    pub mod wsf_sailing_lifecycle_notifications;
    pub mod wsf_schedule_pair_refresh;
    pub mod wsf_schedule_provider_postgres;
    pub mod wsf_schedule_refresh;
    pub mod wsf_schedule_route_json;
    pub mod wsf_schedule_tidal_merge;
    pub mod wsf_scheduled_forecast;
    pub mod wsf_seed;
    pub mod wsf_short_refresh;
    pub mod wsf_short_refresh_async_effects;
    pub mod wsf_short_refresh_json;
    pub mod wsf_terminal_cache_effects;
    pub mod wsf_terminal_model_cache;
    pub mod wsf_terminal_refresh;
    pub mod wsf_terminal_refresh_async_provider;
    pub mod wsf_ticket_curl_transport;
    pub mod wsf_ticket_document_projection;
    pub mod wsf_ticket_provider;
    pub mod wsf_tidal_feed;
    pub mod wsf_vessel_metadata_async;
    pub mod wsf_vessel_metadata_refresh;
    pub mod wsf_vessel_model_cache;
    pub mod wsf_vessel_status_async;
    pub mod wsf_vessel_status_cache_effects;
    pub mod wsf_vessel_status_projection;
    pub mod wsf_vessel_status_provider;
    pub mod wsf_vessel_status_refresh;
}

// the native fixtures resolve these exact source modules at the original crate root
#[cfg(test)]
pub use http::{
    body_policy, early_policy, ingress_dispatch, native_access, native_authentication_service,
    native_candidate_receipt_service, native_candidate_response, native_candidate_semantics,
    native_config_service_output, native_config_service_reads, native_config_task_receipt,
    native_configuration, native_ingress_gate, native_policy_status,
    native_terminal_candidate_proof_service, native_terminal_config_loader,
    native_terminal_config_sql_adapter, native_terminal_presence_lock_adapter,
    native_terminal_proof_effects, native_terminal_proof_write_sql_adapter, rate_limit,
};

// the actual ad application fixtures import these two original root aliases
#[cfg(test)]
pub use api::{ad_exposure_route, ad_mutation_route};

// existing standalone job fixtures resolve these exact aliases at the crate root
#[cfg(test)]
pub use jobs::{
    ad_exposure_cleanup, ad_exposure_cleanup_async, admin_operation, admin_operation_acquisition,
    admin_operation_run, admitted_supporter_reconcile_actual, automatic_leaderboard_cleanup,
    capacity_observation_retention, current_scheduler_clock, current_scheduler_direct_dispatch,
    current_scheduler_direct_jobs, current_scheduler_job_sink, current_scheduler_owner_dispatch,
    current_scheduler_queue, current_scheduler_registrations, current_scheduler_startup,
    fare_catalog_refresh, forecast_postgres_crossing, leaderboard_vessel_snapshot_ingestion,
    leaderboard_vessel_snapshot_row, ownership, push_queue_submit, schedule,
    supporter_entitlement_reconcile, supporter_provider_action_window_cleanup,
    supporter_provider_action_window_cleanup_async, supporter_recovery_scheduled_actual,
    tide_forecast_refresh, wsf_admitted_exact_short, wsf_admitted_long_child,
    wsf_admitted_notifying_body, wsf_admitted_registry_dispatch, wsf_admitted_schedule_child,
    wsf_admitted_short_body, wsf_admitted_standalone_bodies, wsf_admitted_startup_children,
    wsf_camera_refresh, wsf_corrected_departure, wsf_gps_delay, wsf_job_json_async_provider,
    wsf_job_json_provider, wsf_json_provider, wsf_json_shape, wsf_long_refresh,
    wsf_normal_route_vessels, wsf_notification_cache_source, wsf_notification_model_directory,
    wsf_notifying_refresh, wsf_owned_schedule_crossing, wsf_public_schedule_cache,
    wsf_route_refresh, wsf_schedule_pair_refresh, wsf_schedule_refresh, wsf_scheduled_forecast,
    wsf_seed, wsf_short_refresh, wsf_short_refresh_json, wsf_terminal_model_cache,
    wsf_terminal_refresh, wsf_vessel_metadata_refresh, wsf_vessel_model_cache,
    wsf_vessel_status_async, wsf_vessel_status_projection, wsf_vessel_status_provider,
    wsf_vessel_status_refresh,
};

pub mod persistence {
    pub mod account_deletion_service;
    pub mod account_deletion_supporter_sql;
    pub mod ad_exposure_claim;
    pub mod ad_exposure_cleanup_sql;
    pub mod ad_exposure_issue;
    pub mod ad_public_serving;
    pub mod ad_serving_sql;
    pub mod ad_serving_task_bridge;
    pub mod admin_ad_campaign_sql;
    pub mod admin_content_sql;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical whitespace helper"
    )]
    pub mod admin_feature_policy_sql;
    pub mod admin_leaderboard_moderation_sql;
    pub mod admin_notification_status_sql;
    pub mod admin_operation_sql;
    pub mod admin_session_revocation_sql;
    pub mod admin_terminal_locations_sql;
    pub mod admin_ticket_settings_sql;
    pub mod admin_user_support_sql;
    pub mod authenticated_enrollment_account;
    pub mod automatic_enrollment_cleanup;
    pub mod automatic_leaderboard_cleanup_sql;
    pub mod capacity_observation_retention_adapter;
    pub mod capacity_observation_sql;
    pub mod demand_event_pg_params;
    pub mod demand_event_pg_results;
    pub mod demand_event_school_cleanup_sql;
    pub mod demand_event_write_sql;
    pub mod fill_timing_observation_read;
    pub mod google_routes_usage;
    pub mod keyed_find_or_create;
    pub mod leaderboard_vessel_snapshot_sql;
    pub mod native_candidate_receipt_sql;
    pub mod native_enrollment_admission;
    pub mod native_enrollment_conflict;
    pub mod native_enrollment_create;
    pub mod native_enrollment_create_service;
    pub mod native_enrollment_expiry;
    pub mod native_enrollment_health_ack;
    pub mod native_enrollment_health_ack_service;
    pub mod native_enrollment_revocation;
    pub mod native_enrollment_rotate;
    pub mod native_enrollment_rotate_service;
    pub mod native_enrollment_sql;
    pub mod native_enrollment_token_timing;
    pub mod native_subject_policy_transaction;
    pub mod native_terminal_config_read_sql;
    pub mod native_terminal_presence_lock_sql;
    pub mod native_terminal_proof_write_sql;
    pub mod native_unique_enrollment_authentication;
    pub mod normal_route_vessel_sql;
    pub mod notification_user_settings_sql;
    pub mod pool_policy;
    pub mod pool_timers;
    pub mod public_content_sql;
    pub mod public_fare_sql;
    pub mod public_feature_sql;
    pub mod public_leaderboard_sql;
    pub mod revenuecat_subscription_normalization;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod revenuecat_subscriptions_source;
    pub mod revenuecat_webhook_inbox;
    pub mod revenuecat_webhook_processor;
    pub mod supporter_customer_admission;
    pub mod supporter_management_admission;
    pub mod supporter_management_read_sql;
    pub mod supporter_pending_recovery;
    pub mod supporter_preference_application;
    pub mod supporter_preference_read_write_bridge;
    pub mod supporter_provider_action_window_cleanup_sql;
    pub mod supporter_reconcile_application;
    pub mod supporter_reconcile_commit;
    pub mod supporter_reconcile_lease;
    pub mod supporter_reconcile_projection;
    pub mod supporter_reconcile_request;
    pub mod supporter_reconcile_run_bridge;
    pub mod supporter_reconcile_transport_bridge;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod supporter_runtime_read;
    pub mod supporter_status_application;
    pub mod supporter_status_read_bridge;
    pub mod user_settings_sql;
    pub mod user_ticket_cache_sql;
    pub mod wsf_bulletin_sql;
    pub mod wsf_capacity_crossing_sql;
    pub mod wsf_capacity_observation_insert;
    pub mod wsf_corrected_departure_sql;
    pub mod wsf_terminal_docks_sql;
}

pub mod api {
    pub mod account_deletion_effects;
    pub mod account_ordinary_dispatch;
    pub mod address_suggestions;
    pub mod admin_business_ordinary_dispatch;
    pub mod admin_content_application;
    pub mod admin_content_policy;
    pub mod admin_content_route_wire;
    pub mod admin_content_service;
    pub mod admin_feature_application;
    pub mod admin_feature_policy;
    pub mod admin_feature_route_wire;
    pub mod admin_force_sign_out_route;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical string-number coercion"
    )]
    pub mod admin_leaderboard_moderation;
    pub mod admin_leaderboard_moderation_application;
    pub mod admin_leaderboard_moderation_route_wire;
    pub mod admin_leaderboard_moderation_service;
    pub mod admin_legacy_feature_route;
    pub mod admin_notification_application;
    pub mod admin_notification_policy;
    pub mod admin_notification_route_wire;
    pub mod admin_notification_send;
    pub mod admin_notification_service;
    pub mod admin_notification_status;
    pub mod admin_openai_camera;
    pub mod admin_openai_camera_route_wire;
    pub mod admin_operations_route;
    pub mod admin_operations_route_wire;
    pub mod admin_terminal_locations;
    pub mod admin_terminal_locations_route_wire;
    pub mod admin_test_safe_confirmation;
    pub mod admin_ticket_settings;
    pub mod admin_ticket_settings_route_wire;
    pub mod admin_user_data_delete;
    pub mod admin_user_data_delete_wire;
    pub mod admin_user_read_wire;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical whitespace helper"
    )]
    pub mod admin_user_support;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the exact canonical string-number coercion"
    )]
    pub mod admin_users_list;
    pub mod ads_ordinary_dispatch;
    pub mod alert_metadata_wire;
    pub mod authenticated_enrollment_account_route;
    pub mod authenticated_enrollment_lifecycle_configuration;
    pub mod authenticated_enrollment_lifecycle_route;
    pub mod authenticated_enrollment_lifecycle_wire;
    pub mod authenticated_enrollment_revoke_route;
    pub mod authenticated_leaderboard_route;
    pub mod bulletin_refresh;
    pub mod camera_ai_crop_service;
    pub mod camera_ai_crop_service_application;
    pub mod camera_ai_lifecycle_service;
    pub mod camera_ai_lifecycle_service_application;
    pub mod camera_ai_mutation;
    pub mod camera_ai_read_application;
    pub mod camera_ai_read_wire;
    pub mod camera_ai_status_service;
    pub mod camera_ai_status_service_adapter;
    pub mod camera_capture_import_service;
    pub mod camera_capture_import_service_application;
    pub mod camera_capture_lifecycle_service;
    pub mod camera_capture_mutation;
    pub mod camera_capture_mutation_wire;
    pub mod camera_capture_summary_service;
    pub mod camera_capture_validation;
    pub mod camera_detect_current;
    pub mod camera_detect_current_wire;
    pub mod camera_diagnostic_dispatch;
    pub mod camera_diagnostic_document_mutation;
    pub mod camera_diagnostic_document_mutation_wire;
    pub mod camera_diagnostic_read_wire;
    pub mod camera_diagnostic_reads;
    pub mod camera_frames;
    pub mod camera_line_detection;
    pub mod current_schedule;
    pub mod development_alert_route;
    pub mod development_alert_route_wire;
    pub mod fares;
    pub mod feature_me;
    pub mod ios_migration;
    pub mod ios_migration_route_wire;
    pub mod leaderboard_ordinary_dispatch;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod leaderboards;
    pub mod native_enrollment_lifecycle_input;
    pub mod operation_match;
    pub mod ordinary_account_delete_application;
    pub mod ordinary_account_extended_mutation_terminal_application;
    pub mod ordinary_account_mutation_application;
    pub mod ordinary_account_mutation_composition_application;
    pub mod ordinary_account_read_application;
    pub mod ordinary_account_read_terminal_application;
    pub mod ordinary_account_status_application;
    pub mod ordinary_account_status_terminal_application;
    pub mod ordinary_admin_ads_campaign_mutation_application;
    pub mod ordinary_admin_ads_configuration_mutation_application;
    pub mod ordinary_admin_ads_mutation_composition_application;
    pub mod ordinary_admin_ads_read_application;
    pub mod ordinary_admin_ads_report_share_mutation_application;
    pub mod ordinary_admin_business_mutation_composition_application;
    pub mod ordinary_admin_camera_mutation_composition_application;
    pub mod ordinary_admin_content_application;
    pub mod ordinary_admin_content_notification_read_terminal_application;
    pub mod ordinary_admin_leaderboard_camera_read_terminal_application;
    pub mod ordinary_admin_leaderboard_mutation_application;
    pub mod ordinary_admin_leaderboard_read_application;
    pub mod ordinary_admin_legacy_settings_application;
    pub mod ordinary_admin_mutation_application;
    pub mod ordinary_admin_notification_policy_mutation_application;
    pub mod ordinary_admin_notification_preview_application;
    pub mod ordinary_admin_notification_read_application;
    pub mod ordinary_admin_notification_send_application;
    pub mod ordinary_admin_openai_camera_application;
    pub mod ordinary_admin_operation_run_application;
    pub mod ordinary_admin_operations_read_application;
    pub mod ordinary_admin_read_application;
    pub mod ordinary_admin_read_composition_application;
    pub mod ordinary_admin_read_terminal_application;
    pub mod ordinary_admin_root_application;
    pub mod ordinary_admin_user_mutation_application;
    pub mod ordinary_admin_user_read_application;
    pub mod ordinary_ads_application;
    pub mod ordinary_ads_development_composition_application;
    pub mod ordinary_ads_terminal_application;
    pub mod ordinary_api_dispatch;
    pub mod ordinary_application_dispatch;
    pub mod ordinary_authenticated_read_terminal_application;
    pub mod ordinary_buffered_output;
    pub mod ordinary_cached_schedule_post_application;
    pub mod ordinary_cached_wsf;
    pub mod ordinary_cached_wsf_terminal_application;
    pub mod ordinary_camera_ai_mutation_application;
    pub mod ordinary_camera_detect_current_application;
    pub mod ordinary_camera_diagnostic_mutation_application;
    pub mod ordinary_camera_diagnostic_read_application;
    pub mod ordinary_camera_output;
    pub mod ordinary_development_alert_application;
    pub mod ordinary_development_guard_application;
    pub mod ordinary_fare_quote_application;
    pub mod ordinary_fare_quote_terminal_application;
    pub mod ordinary_ingress_policy_wire;
    pub mod ordinary_intake_terminal;
    pub mod ordinary_ios_migration_application;
    pub mod ordinary_leaderboard_account_mutation_application;
    pub mod ordinary_leaderboard_account_read_application;
    pub mod ordinary_leaderboard_enrollment_account_application;
    pub mod ordinary_leaderboard_enrollment_lifecycle_application;
    pub mod ordinary_leaderboard_mutation_composition_application;
    pub mod ordinary_leaderboard_options;
    pub mod ordinary_nonadmin_read_root_application;
    pub mod ordinary_nonadmin_root_application;
    pub mod ordinary_nonadmin_root_execution;
    pub mod ordinary_nonwsf_terminal_application;
    pub mod ordinary_options_auth;
    pub mod ordinary_options_child;
    pub mod ordinary_ota_manifest_application;
    pub mod ordinary_ota_schedule_terminal_application;
    pub mod ordinary_owner_admin_mutation_composition_application;
    pub mod ordinary_private_buffered_output;
    pub mod ordinary_public_auxiliary_terminal_application;
    pub mod ordinary_public_camera_diagnostic_read_application;
    pub mod ordinary_public_leaderboard_application;
    pub mod ordinary_public_nonwsf_application;
    pub mod ordinary_public_terminal_application;
    pub mod ordinary_public_wsf_root_application;
    pub mod ordinary_root_admin_mutation_application;
    pub mod ordinary_schedule_read_application;
    pub mod ordinary_supporter_application;
    pub mod ordinary_ticket_read_terminal_application;
    pub mod ordinary_wsf_camera_application;
    pub mod ordinary_wsf_camera_terminal_application;
    pub mod ordinary_wsf_refresh_application;
    pub mod ordinary_wsf_refresh_terminal_application;
    pub mod ordinary_wsf_schedule_terminal_application;
    pub mod ota_manifest;
    pub mod ota_manifest_route_wire;
    pub mod ota_schedule_ordinary_dispatch;
    pub mod owner_admin_options;
    pub mod owner_admin_ordinary_dispatch;
    pub mod public_content_read;
    pub mod public_fare_catalog_service;
    pub mod public_fare_route;
    pub mod public_fare_route_wire;
    pub mod public_fare_task_owner;
    pub mod public_feature_read;
    pub mod public_feature_route;
    pub mod public_leaderboard_read;
    pub mod public_leaderboard_route;
    pub mod public_nonwsf_dispatch;
    pub mod public_read_wire;
    pub mod public_schedule_json;
    pub mod public_schedule_route_wire;
    pub mod public_schedule_service;
    pub mod public_schedule_wire;
    pub mod public_schedule_wire_slot;
    pub mod public_schedule_wire_vessel;
    pub mod request_refresh_flight;
    pub mod ticket_delete;
    pub mod ticket_delete_route_wire;
    #[expect(
        clippy::duplicate_mod,
        reason = "standalone owner uses the canonical whitespace helper"
    )]
    pub mod ticket_lookup_ids;
    pub mod ticket_lookup_service;
    pub mod ticket_read_route;
    pub mod ticket_read_route_wire;
    pub mod user_read;
    pub mod user_route_wire;
    pub mod user_settings_application;
    pub mod user_update;
    pub mod vessel_refresh;
    pub mod wsf_bulletin_refresh_actual;
    pub mod wsf_camera_public_wire;
    pub mod wsf_ordinary_dispatch;
    pub mod wsf_public_route_wire;
    pub mod wsf_public_routes;
    pub mod wsf_public_schedule_read;
    pub mod wsf_route_public_wire;
    pub mod wsf_terminal_public_wire;
    pub mod wsf_ticket_lookup_adapter;
    pub mod wsf_vessel_public_wire;
    pub mod wsf_vessel_refresh_actual;
    pub use operation_match::{
        MatchedOperation, match_health_operation, match_operation, match_public_operation,
    };
    pub mod ad_application_effects;
    pub mod ad_exposure_route;
    pub mod ad_mutation_route;
    pub mod ad_report_application;
    pub mod ad_report_route_wire;
    pub mod ad_report_service;
    pub mod ad_report_surface;
    pub mod ad_route_wire;
    pub mod admin_ad_campaign_mutations;
    pub mod admin_ad_campaign_route_wire;
    pub mod admin_ad_campaign_routes;
    pub mod admin_ad_campaign_schedule;
    pub mod admin_ad_campaign_service;
    pub mod admin_ad_configuration_route_wire;
    pub mod admin_ad_configuration_routes;
    pub mod admin_ad_inventory_route;
    pub mod admin_ad_inventory_route_wire;
    pub mod fill_timing;
    pub mod fill_timing_adapter;
    pub mod google_places_provider;
    pub mod google_provider_json;
    pub mod google_routes_provider;
    pub mod paid_public_request_json;
    pub mod paid_public_routes;
    pub mod public_features;
    pub mod sailing_chance;
    pub mod sailing_recommendation_compute;
    pub mod sailing_recommendation_identity;
    pub mod sailing_recommendation_service;
    pub mod sailing_recommendation_wire;
    pub mod sailing_recommendations;
    pub mod supporter_application_effects;
    pub mod supporter_management;
    pub mod supporter_management_application;
    pub mod supporter_management_route_wire;
    pub mod supporter_preferences;
    pub mod supporter_preferences_route_wire;
    pub mod supporter_status_route;
    pub mod supporter_status_route_wire;
    pub mod terminals;
    pub mod tickets;
    pub mod user_delete;
    pub mod vessels;
}

#[cfg(test)]
#[path = "contract/source_graph_tests.rs"]
mod generated_contract_tests;

// the body policy rejection uses the exact generated native policy type
#[test]
fn body_policy_uses_shared_generated_native_contract() {
    use crate::{
        contract::generated_native_checkin_policy::AutomaticCheckinOutcome, http::body_policy,
    };
    let outcome: AutomaticCheckinOutcome =
        body_policy::native_checkin_policy::AutomaticCheckinOutcome::MalformedPayload;
    assert_eq!(outcome, AutomaticCheckinOutcome::MalformedPayload);
}

// every public metadata route is matched by the actual source router, in canonical order
#[test]
fn canonical_public_operations_select_the_actual_route() {
    // exercise each actual canonical operation once
    for operation in contract::PUBLIC_API_OPERATIONS {
        let target = operation
            .path
            .split('/')
            .map(|segment| {
                // substitute only a declared parameter placeholder
                if segment.starts_with('{') && segment.ends_with('}') {
                    "fixture"
                } else {
                    segment
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        let method = match operation.method {
            contract::HttpMethod::Delete => "DELETE",
            contract::HttpMethod::Get => "GET",
            contract::HttpMethod::Head => "HEAD",
            contract::HttpMethod::Post => "POST",
        };
        let ingress = http::ingress_dispatch::dispatch(http::ingress_dispatch::IngressRequest {
            production: false,
            transport: http::early_policy::PeerTransport::Direct { tls: false },
            method,
            target: &target,
            authority: Some("ferry.fyi"),
            hostname: None,
        });
        assert!(matches!(
            ingress.mount,
            http::ingress_dispatch::IngressMount::OrdinaryApi(_)
        ));
        let matched = api::match_public_operation(method, &target).expect("canonical public path");
        assert_eq!(matched.operation_id, operation.operation_id);
    }
}

// the ticket, ota and account deletion handlers share canonical generated type identities
#[test]
fn public_route_generated_types_are_canonical() {
    let ticket: contract::generated_tickets::Ticket = api::tickets::Ticket {
        description: String::new(),
        expiration_date: None,
        id: String::from("fixture"),
        name: String::new(),
        plu: String::new(),
        price: String::new(),
        status: String::new(),
        uses_remaining: 0.0,
        source_updated_at: Some(None),
    };
    assert_eq!(ticket.source_updated_at, Some(None));

    let channel: contract::generated_ota::OtaChannel = api::ota_manifest::OtaChannel::Production;
    assert_eq!(channel.as_str(), "production");

    let result: contract::generated_user::AccountDeletionResult =
        api::user_delete::AccountDeletionResult {
            status: api::user_delete::AccountDeletionStatus::Complete,
        };
    assert_eq!(result.status.as_str(), "complete");
}

// a newly composed owner authorizer has no pending identity flights or waiters
#[test]
fn initial_owner_authorization_has_no_pending_waiters() {
    let owner = http::application_owner::OwnerAuthorizer::new();
    assert_eq!(owner.pending_waiter_count("fixture-subject"), 0);
}
