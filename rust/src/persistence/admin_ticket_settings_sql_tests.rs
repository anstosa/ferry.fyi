use super::*;
use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy)]
enum Plan {
    Existing(&'static str),
    Missing,
    Race,
}

struct Transport {
    plan: Plan,
    trace: Vec<&'static str>,
    update: Option<AdminTicketSettingsUpdateBind>,
}

impl Transport {
    /// Build one deterministic inert singleton plan.
    fn new(plan: Plan) -> Self {
        Self {
            plan,
            trace: Vec::new(),
            update: None,
        }
    }
}

impl AdminTicketSettingsSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// Start the source internal transaction.
    fn begin_control(&mut self) -> impl Future<Output = Result<u8, Self::Error>> + Send {
        self.trace.push("begin");
        ready(Ok(7))
    }

    /// Return the planned raw row in the exact source scope.
    fn select_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, u8>,
        sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, ADMIN_TICKET_SETTINGS_SELECT_SQL);
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        ready(match scope {
            KeyedReadScope::Inside(token) => {
                assert_eq!(*token, 7);
                self.trace.push("select-inside");
                match self.plan {
                    Plan::Existing(profile) => Ok(Some(row(profile))),
                    Plan::Missing | Plan::Race => Ok(None),
                }
            }
            KeyedReadScope::Outside => {
                self.trace.push("select-outside");
                assert!(matches!(self.plan, Plan::Race));
                Ok(Some(row("identified-contact")))
            }
        })
    }

    /// Sample the creation clock only after an absent read.
    fn sample_create_millis(&mut self) -> i64 {
        self.trace.push("create-clock");
        1_775_000_000_000
    }

    /// Create or expose the exact conflict-reread branch.
    fn insert_control<'a>(
        &'a mut self,
        transaction: &'a mut u8,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, ADMIN_TICKET_SETTINGS_CREATE_SQL);
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        assert_eq!(bind.created_updated_at_millis, 1_775_000_000_000);
        self.trace.push("insert");
        ready(match self.plan {
            Plan::Missing => Ok(Some(row("identified-contact"))),
            Plan::Race => Ok(None),
            Plan::Existing(_) => panic!("existing row cannot insert"),
        })
    }

    /// Observe the internal transaction commit.
    fn commit_control(
        &mut self,
        transaction: u8,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 7);
        self.trace.push("commit");
        ready(Ok(()))
    }

    /// Sample the update clock only for dirty raw state.
    fn sample_update_millis(&mut self) -> i64 {
        self.trace.push("update-clock");
        1_775_000_000_123
    }

    /// Capture the exact dirty update bind.
    fn update_control(
        &mut self,
        sql: &'static str,
        key: &'static str,
        bind: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, ADMIN_TICKET_SETTINGS_UPDATE_SQL);
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        self.trace.push("update");
        self.update = Some(bind);
        ready(Ok(()))
    }
}

/// Build one exact singleton fixture row.
fn row(profile: &str) -> TicketLookupControlRow {
    TicketLookupControlRow {
        key: TICKET_LOOKUP_CONTROL_KEY.into(),
        user_agent_profile: profile.into(),
    }
}

/// Settle only intentionally ready fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert future pending"),
    }
}

/// Verify actual source projection, corrupt-row default and outbound user agent.
#[test]
fn projection_and_user_agent_match_source() {
    let mut transport = Transport::new(Plan::Existing("broken-profile"));
    let settings = settle(read_ticket_settings(&mut transport)).expect("settings");
    assert_eq!(settings.cache_ttl_seconds, 1800.0);
    assert_eq!(
        settings.selected_user_agent_profile,
        TicketLookupUserAgentProfileId::IdentifiedContact
    );
    assert_eq!(settings.user_agent_profiles().len(), 3);
    assert_eq!(
        settings
            .user_agent_profiles()
            .iter()
            .map(|profile| profile.id)
            .collect::<Vec<_>>(),
        TICKET_LOOKUP_USER_AGENT_PROFILES
            .iter()
            .map(|profile| profile.id)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        settle(read_ticket_user_agent(&mut Transport::new(Plan::Existing(
            "broken-profile"
        ))))
        .unwrap(),
        TICKET_LOOKUP_USER_AGENT_PROFILES[0].user_agent
    );
    println!(
        "ADMIN_TICKET_SOURCE\t{}\t{}\t{}",
        settings.cache_ttl_seconds,
        settings.selected_user_agent_profile.as_str(),
        settings.user_agent_profiles().len()
    );
}

/// Verify no dirty update or clock occurs for the exact stored profile.
#[test]
fn unchanged_profile_skips_update() {
    let mut transport = Transport::new(Plan::Existing("identified-product"));
    let settings = settle(save_ticket_settings(
        &mut transport,
        TicketLookupUserAgentProfileId::IdentifiedProduct,
    ))
    .unwrap();
    assert_eq!(
        settings.selected_user_agent_profile,
        TicketLookupUserAgentProfileId::IdentifiedProduct
    );
    assert_eq!(transport.trace, ["begin", "select-inside", "commit"]);
    assert_eq!(transport.update, None);
}

/// Verify corrupt stored state is dirty even though its public projection uses the default.
#[test]
fn corrupt_profile_update_uses_validated_selection() {
    let mut transport = Transport::new(Plan::Existing("broken-profile"));
    let settings = settle(save_ticket_settings(
        &mut transport,
        TicketLookupUserAgentProfileId::IdentifiedContact,
    ))
    .unwrap();
    assert_eq!(
        settings.selected_user_agent_profile,
        TicketLookupUserAgentProfileId::IdentifiedContact
    );
    assert_eq!(
        transport.trace,
        ["begin", "select-inside", "commit", "update-clock", "update"]
    );
    assert_eq!(
        transport.update,
        Some(AdminTicketSettingsUpdateBind {
            profile: TicketLookupUserAgentProfileId::IdentifiedContact,
            updated_at_millis: 1_775_000_000_123
        })
    );
}

/// Verify absent creation and primary-key race preserve shared source ordering.
#[test]
fn find_or_create_paths_and_sql_match_source() {
    let mut missing = Transport::new(Plan::Missing);
    assert_eq!(
        settle(load_ticket_control(&mut missing)).unwrap(),
        row("identified-contact")
    );
    assert_eq!(
        missing.trace,
        ["begin", "select-inside", "create-clock", "insert", "commit"]
    );
    let mut race = Transport::new(Plan::Race);
    assert_eq!(
        settle(load_ticket_control(&mut race)).unwrap(),
        row("identified-contact")
    );
    assert_eq!(
        race.trace,
        [
            "begin",
            "select-inside",
            "create-clock",
            "insert",
            "select-outside",
            "commit"
        ]
    );
    println!("ADMIN_TICKET_SQL\tselect\t{ADMIN_TICKET_SETTINGS_SELECT_SQL}");
    println!("ADMIN_TICKET_SQL\tinsert\t{ADMIN_TICKET_SETTINGS_CREATE_SQL}");
    println!("ADMIN_TICKET_SQL\tupdate\t{ADMIN_TICKET_SETTINGS_UPDATE_SQL}");
}
