use super::*;

/// An inert local partition for normal request accounting.
fn fixture() -> IpPartition {
    IpPartition::from_trusted_text("192.0.2.10").unwrap()
}

// Match both mounted limiter instances and their source header append order.
#[test]
fn owner_debugger_accounts_for_ai_then_debugger() {
    let limits = CameraDiagnosticRateLimits::default();
    let admission = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        fixture(),
        1000,
        [0; 6],
    );
    assert!(admission.admitted);
    assert_eq!(admission.headers.len(), 2);
    assert!(admission.headers[0].policy.contains("q=120; w=60"));
    assert!(admission.headers[1].policy.contains("q=60; w=60"));
    assert!(admission.headers[0].rate_limit.contains("r=119; t=60"));
    assert!(admission.headers[1].rate_limit.contains("r=59; t=60"));
    let ai = limits.admit(CameraDiagnosticRatePath::OwnerAi, fixture(), 1000, [0; 6]);
    assert_eq!(ai.headers.len(), 1);
    assert!(ai.headers[0].rate_limit.contains("r=118; t=60"));
    let public = limits.admit(
        CameraDiagnosticRatePath::PublicDebugger,
        fixture(),
        1000,
        [0; 6],
    );
    assert!(public.headers[0].rate_limit.contains("r=59; t=60"));
}

// Keep independently exhausted budgets and the installed raw refusal response.
#[test]
fn independent_budgets_stop_at_the_first_refusal() {
    let limits = CameraDiagnosticRateLimits::default();
    // exercise sixty normal owner debugger requests
    for _ in 0..60 {
        assert!(
            limits
                .admit(
                    CameraDiagnosticRatePath::OwnerDebugger,
                    fixture(),
                    1000,
                    [0; 6]
                )
                .admitted
        );
    }
    let blocked = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        fixture(),
        1000,
        [0; 6],
    );
    assert_eq!(
        blocked.refusal(),
        Some(b"{\"error\":\"Rate limit exceeded\"}\n".as_slice())
    );
    assert_eq!(blocked.headers[0].retry_after, None);
    assert_eq!(blocked.headers[1].retry_after, Some(60));
    // the independently admitted AI requests reach their original larger budget
    for _ in 61..120 {
        assert!(
            limits
                .admit(CameraDiagnosticRatePath::OwnerAi, fixture(), 1000, [0; 6])
                .admitted
        );
    }
    let blocked = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        fixture(),
        1000,
        [0; 6],
    );
    assert!(!blocked.admitted);
    assert_eq!(blocked.headers.len(), 1);
    assert_eq!(blocked.headers[0].retry_after, Some(60));
    // the next established minute permits normal traffic again
    let renewed = limits.admit(
        CameraDiagnosticRatePath::OwnerDebugger,
        fixture(),
        61_000,
        [0; 6],
    );
    assert!(renewed.admitted);
    assert_eq!(renewed.headers.len(), 2);
}
