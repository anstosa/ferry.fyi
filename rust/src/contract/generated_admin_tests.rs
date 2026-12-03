//! Direct Rust checks for the generated owner-admin contract.

#![forbid(unsafe_code)]

#[path = "generated_admin.rs"]
pub mod admin;

use admin::{
    ADMIN_CONFIRMATION_ACTIONS, AdminConfirmationAction, AdminConfirmationPayload, AdminUserList,
    AdminUserListItem,
};

/// Every declared action round-trips exactly without admitting unknown inputs.
#[test]
fn confirmation_parser_obeys_the_canonical_allowlist() {
    assert_eq!(ADMIN_CONFIRMATION_ACTIONS.len(), 27);
    assert_eq!(
        ADMIN_CONFIRMATION_ACTIONS[0],
        AdminConfirmationAction::ClearCache
    );
    assert_eq!(
        ADMIN_CONFIRMATION_ACTIONS[26],
        AdminConfirmationAction::UpdateCrawlerPolicy
    );
    // verify the generated parser agrees with every typed constant slot
    for action in ADMIN_CONFIRMATION_ACTIONS {
        assert_eq!(
            AdminConfirmationAction::parse(action.as_str()),
            Some(*action)
        );
    }
    assert_eq!(AdminConfirmationAction::parse("Force-Sign-Out"), None);
    assert_eq!(AdminConfirmationAction::parse("delete-everything"), None);
    let proof = AdminConfirmationPayload {
        action: AdminConfirmationAction::TestSafeMutation,
        confirmation: "inert-fixture".into(),
        target: "fixture:safe".into(),
    };
    assert_eq!(proof.action.as_str(), "test-safe-mutation");
}

/// Keep the directory projection narrow and the email genuinely optional.
#[test]
fn directory_shape_keeps_optional_email_and_numeric_paging() {
    let list = AdminUserList {
        items: vec![AdminUserListItem {
            email: None,
            subject: "auth0|fixture".into(),
        }],
        page: 1.0,
        page_size: 20.0,
        total: 1.0,
    };
    assert_eq!(list.page_size, 20.0);
    assert!(list.items[0].email.is_none());
}
