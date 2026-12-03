#[path = "generated_alert_subscriptions.rs"]
pub mod generated_alert_subscriptions;
#[path = "generated_seo.rs"]
pub mod generated_seo;
#[path = "generated_supporter.rs"]
pub mod generated_supporter;

pub mod contract {
    pub use crate::{generated_alert_subscriptions, generated_seo, generated_supporter};
}

#[path = "generated_user.rs"]
pub mod generated_user;

use contract::{
    generated_alert_subscriptions::AlertSubscriptionChannel,
    generated_seo::JsonValue,
    generated_supporter::{SupporterLifecycleState, SupporterSummary},
};
use generated_user::*;

/// Prove imported generated identities remain nominally identical.
#[test]
fn reuses_canonical_alert_supporter_and_json_types() {
    let channel: AlertSubscriptionChannel =
        generated_user::AlertSubscriptionChannel::SailingUpdates;
    let supporter = SupporterSummary {
        active: true,
        active_until: None,
        ads_enabled: true,
        lifecycle_state: SupporterLifecycleState::Active,
        resolved: true,
        revision: "v1:0:1".to_owned(),
    };
    let user_supporter: generated_user::SupporterSummary = supporter.clone();
    let json: generated_user::JsonValue = JsonValue::Null;
    assert_eq!(channel.as_str(), "sailing-updates");
    assert_eq!(user_supporter, supporter);
    assert_eq!(json, JsonValue::Null);
}

/// Prove absence, explicit undefined, null, and false remain distinct states.
#[test]
fn preserves_optional_undefined_nullable_and_false_states() {
    let absent: OptionalProperty<Option<String>> = OptionalProperty::Absent;
    let undefined: OptionalProperty<Option<String>> = OptionalProperty::Undefined;
    let null = OptionalProperty::Value(None::<String>);
    let value = OptionalProperty::Value(Some("token".to_owned()));
    assert_ne!(absent, undefined);
    assert_ne!(undefined, null);
    assert_ne!(null, value);
    assert_ne!(
        OptionalProperty::Value(false),
        OptionalProperty::<bool>::Undefined
    );
}

/// Prove the dynamic CurrentUser index does not discard unknown or undefined keys.
#[test]
fn preserves_current_user_dynamic_properties() {
    let mut user = CurrentUser::new(
        OptionalProperty::Absent,
        OptionalProperty::Undefined,
        OptionalProperty::Absent,
        OptionalProperty::Value("auth0|one".to_owned()),
        OptionalProperty::Absent,
    );
    assert_eq!(
        user.insert_additional_property(
            "custom_json".to_owned(),
            CurrentUserValue::Json(JsonValue::Number(1.5)),
        ),
        Ok(None)
    );
    assert_eq!(
        user.insert_additional_property(
            "explicit_undefined".to_owned(),
            CurrentUserValue::Undefined,
        ),
        Ok(None)
    );
    assert_eq!(
        user.insert_additional_property(
            "custom_strings".to_owned(),
            CurrentUserValue::StringArray(vec!["a".to_owned(), "b".to_owned()]),
        ),
        Ok(None)
    );
    assert_eq!(user.additional_properties().len(), 3);
    assert_eq!(
        user.additional_properties().get("explicit_undefined"),
        Some(&CurrentUserValue::Undefined)
    );
    assert_eq!(
        user.additional_properties().get("custom_json"),
        Some(&CurrentUserValue::Json(JsonValue::Number(1.5)))
    );
}

/// Prove dynamic properties cannot shadow any known CurrentUser field.
#[test]
fn rejects_known_current_user_dynamic_property_keys() {
    let mut user = CurrentUser::new(
        OptionalProperty::Absent,
        OptionalProperty::Absent,
        OptionalProperty::Absent,
        OptionalProperty::Absent,
        OptionalProperty::Absent,
    );
    let cases = [
        (
            "app_metadata",
            CurrentUserAdditionalPropertyError::AppMetadata,
        ),
        (
            "favoriteRouteIds",
            CurrentUserAdditionalPropertyError::FavoriteRouteIds,
        ),
        ("supporter", CurrentUserAdditionalPropertyError::Supporter),
        ("user_id", CurrentUserAdditionalPropertyError::UserId),
        (
            "user_metadata",
            CurrentUserAdditionalPropertyError::UserMetadata,
        ),
    ];
    // reject every source-declared key without partially mutating the map
    for (key, expected) in cases {
        assert_eq!(
            user.insert_additional_property(key.to_owned(), CurrentUserValue::Undefined),
            Err(expected)
        );
    }
    assert!(user.additional_properties().is_empty());
}

/// Prove account-deletion literals and optional acknowledgement remain exact.
#[test]
fn preserves_account_deletion_contract() {
    let payload = AccountDeletionPayload {
        confirmation: ACCOUNT_DELETION_CONFIRMATION.to_owned(),
        continuing_billing_acknowledged: OptionalProperty::Value(false),
    };
    let result = AccountDeletionResult {
        status: AccountDeletionStatus::Complete,
    };
    assert_eq!(payload.confirmation, "DELETE");
    assert_eq!(result.status.as_str(), "complete");
    assert_eq!(
        AccountDeletionStatus::from_wire("complete"),
        Some(AccountDeletionStatus::Complete)
    );
    assert_eq!(AccountDeletionStatus::from_wire("Complete"), None);
}

/// Prove generated source metadata is complete and lowercase.
#[test]
fn preserves_complete_source_and_semantic_hashes() {
    assert_eq!(USER_CONTRACT_GENERATED_EXPORT_COUNT, 10);
    // inspect both generated digests uniformly
    for hash in [USER_CONTRACT_SOURCE_SHA256, USER_CONTRACT_SEMANTIC_SHA256] {
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(hash, hash.to_ascii_lowercase());
    }
}
