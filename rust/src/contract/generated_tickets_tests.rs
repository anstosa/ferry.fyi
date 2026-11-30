#[path = "generated_tickets.rs"]
pub mod generated_tickets;

use generated_tickets::*;

// prove every exact string union retains bidirectional case-sensitive wire identity
#[test]
fn wire_enums_round_trip_exact_literals() {
    for (format, wire) in [
        (TicketCodeFormat::Barcode, "barcode"),
        (TicketCodeFormat::Qr, "qr"),
    ] {
        assert_eq!(format.as_str(), wire);
        assert_eq!(TicketCodeFormat::from_wire(wire), Some(format));
    }
    for (kind, wire) in [
        (TicketProductKind::MultiRide, "multi-ride"),
        (TicketProductKind::SingleRide, "single-ride"),
        (TicketProductKind::Unknown, "unknown"),
    ] {
        assert_eq!(kind.as_str(), wire);
        assert_eq!(TicketProductKind::from_wire(wire), Some(kind));
    }
    assert_eq!(TicketCodeFormat::from_wire("QR"), None);
    assert_eq!(TicketProductKind::from_wire("single_ride"), None);
    assert_eq!(TicketStorageType::Ticket.as_str(), "ticket");
    assert_eq!(ReservationAccountType::Reservation.as_str(), "reservation");
}

// prove the computed profile ID union and const registry retain source ordering and strings
#[test]
fn user_agent_profiles_preserve_computed_identity_and_order() {
    let expected = [
        (
            TicketLookupUserAgentProfileId::IdentifiedContact,
            "identified-contact",
            "Ferry FYI with contact",
            "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)",
        ),
        (
            TicketLookupUserAgentProfileId::IdentifiedProduct,
            "identified-product",
            "Ferry FYI with product URL",
            "FerryFYI/1.0 (+https://ferry.fyi)",
        ),
        (
            TicketLookupUserAgentProfileId::IdentifiedMinimal,
            "identified-minimal",
            "Ferry FYI minimal",
            "FerryFYI/1.0",
        ),
    ];
    for (profile, (id, wire, label, user_agent)) in
        TICKET_LOOKUP_USER_AGENT_PROFILES.iter().zip(expected)
    {
        assert_eq!(profile.id, id);
        assert_eq!(profile.id.as_str(), wire);
        assert_eq!(TicketLookupUserAgentProfileId::from_wire(wire), Some(id));
        assert_eq!(profile.label, label);
        assert_eq!(profile.user_agent, user_agent);
    }
    assert_eq!(
        TicketLookupUserAgentProfileId::from_wire("identified"),
        None
    );
}

// prove optional and nullable fields remain independently representable after generation
#[test]
fn ticket_shapes_preserve_partial_optional_and_nullable_fields() {
    let absent = TicketStorage {
        r#type: TicketStorageType::Ticket,
        id: "saved".to_owned(),
        description: None,
        expiration_date: None,
        name: None,
        plu: None,
        price: None,
        status: None,
        uses_remaining: None,
        added_at: None,
        nickname: None,
        code_format: None,
        source_updated_at: None,
    };
    let explicit_null = TicketStorage {
        source_updated_at: Some(None),
        ..absent.clone()
    };
    let numeric = TicketStorage {
        source_updated_at: Some(Some(1_234.5)),
        ..absent.clone()
    };
    assert_ne!(absent, explicit_null);
    assert_ne!(explicit_null, numeric);
    assert_eq!(absent.id, "saved");
    let account = ReservationAccount {
        r#type: ReservationAccountType::Reservation,
        nickname: None,
        id: "reservation".to_owned(),
        code_format: Some(TicketCodeFormat::Qr),
    };
    assert_eq!(account.r#type.as_str(), "reservation");
}

// prove readonly TypeScript inputs become owned Rust values without changing typed identities
#[test]
fn admin_and_shared_library_shapes_are_constructible() {
    let settings = TicketLookupAdminSettings::new(
        300.0,
        TicketLookupUserAgentProfileId::IdentifiedMinimal,
        TICKET_LOOKUP_USER_AGENT_PROFILES
            .iter()
            .map(|profile| TicketLookupUserAgentProfile {
                id: profile.id,
                label: profile.label.to_owned(),
                user_agent: profile.user_agent.to_owned(),
            })
            .collect(),
    );
    assert_eq!(settings.user_agent_profiles().len(), 3);
    assert_eq!(
        settings.user_agent_profiles()[0].id,
        TicketLookupUserAgentProfileId::IdentifiedContact
    );
    assert_eq!(
        settings.user_agent_profiles()[2].id,
        TicketLookupUserAgentProfileId::IdentifiedMinimal
    );
    assert_eq!(
        settings.selected_user_agent_profile.as_str(),
        "identified-minimal"
    );
    let display = DisplayTicketInfo {
        route_name: Some("Seattle / Bainbridge Island".to_owned()),
        subtitle: None,
        title: "Passenger fare".to_owned(),
    };
    let saved = SavedTicketReference {
        code: "code".to_owned(),
        code_format: TicketCodeFormat::Barcode,
    };
    assert_eq!(display.title, "Passenger fare");
    assert_eq!(saved.code_format.as_str(), "barcode");
}
