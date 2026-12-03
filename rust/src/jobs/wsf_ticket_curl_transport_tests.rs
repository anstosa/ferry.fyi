use std::path::Path;

use super::{
    CONFIG_FILE_NAME, CURL_EXECUTABLE, CURL_STATUS_MARKER, CURL_WRITE_OUT, ChildObservation,
    CustodyDecision, HEADER_FILE_NAME, MAX_CAPTURE_BYTES, OutputObservation, ReapDecision,
    RequestMetadata, SCRATCH_PREFIX, STDERR_FILE_NAME, STDOUT_FILE_NAME, ScratchLayout,
    ScratchObservation, WaitDecision, WsfTicketReconciliation, WsfTicketTransportError,
    build_command_spec, classify_output_length, classify_scratch_identity, decide_custody,
    decide_reap, decide_wait, finalize_cleaned_request, must_poison, parse_curl_output,
    push_config_option, reconciliation_result,
};

/// build one inert ticket metadata fixture.
fn ticket_metadata<'a>(cookie: &'a str, user_agent: &'a str, url: &'a str) -> RequestMetadata<'a> {
    RequestMetadata {
        accept: "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
        accept_language: "en-US,en;q=0.9",
        cookie: Some(cookie),
        follows_redirects: true,
        referer: Some("https://wave2go.wsdot.com/webstore/landingPage?cg=21&c=76"),
        timeout_seconds: 20,
        url,
        user_agent,
    }
}

/// preserve exact source options while keeping secrets out of argv.
#[test]
fn command_plan_preserves_source_options_and_private_values() {
    let nonce = [0xabu8; 16];
    let layout = ScratchLayout::from_nonce(Path::new("/tmp"), &nonce);
    let cookie = "ASP.NET_SessionId=private-cookie";
    let user_agent = "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)";
    let url = "https://wave2go.wsdot.com/webstore/account/ticketLookup.aspx?VisualID=A%20B";
    let spec = build_command_spec(&layout, ticket_metadata(cookie, user_agent, url))
        .expect("build inert command plan");
    let arguments = spec
        .arguments
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        arguments,
        vec![
            "--disable",
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "20",
            "--dump-header",
            layout.header_path.to_str().expect("ascii fixture path"),
            "--output",
            "-",
            "--write-out",
            CURL_WRITE_OUT,
            "--config",
            layout.config_path.to_str().expect("ascii fixture path"),
        ]
    );
    let private_config = String::from_utf8(spec.private_config).expect("utf8 fixture config");
    assert_eq!(
        private_config,
        concat!(
            "user-agent = \"FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)\"\n",
            "header = \"Accept: text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8\"\n",
            "header = \"Accept-Language: en-US,en;q=0.9\"\n",
            "header = \"Cookie: ASP.NET_SessionId=private-cookie\"\n",
            "header = \"Referer: https://wave2go.wsdot.com/webstore/landingPage?cg=21&c=76\"\n",
            "url = \"https://wave2go.wsdot.com/webstore/account/ticketLookup.aspx?VisualID=A%20B\"\n",
        )
    );
    let joined_arguments = arguments.join("\0");
    assert!(!joined_arguments.contains(cookie));
    assert!(!joined_arguments.contains(user_agent));
    assert!(!joined_arguments.contains(url));
}

/// escape config delimiters and reject line injection.
#[test]
fn private_config_framing_is_closed() {
    let mut output = Vec::new();
    push_config_option(&mut output, "header", "Cookie: a=\\\"b").expect("escape inert fixture");
    assert_eq!(
        String::from_utf8(output).expect("utf8 fixture config"),
        "header = \"Cookie: a=\\\\\\\"b\"\n"
    );
    let mut rejected = Vec::new();
    assert_eq!(
        push_config_option(&mut rejected, "header", "Cookie: a=b\nurl=x"),
        Err(WsfTicketTransportError::RequestFailed)
    );
}

/// select the final marker without admitting invalid typed statuses.
#[test]
fn output_framing_uses_the_final_marker() {
    let output = format!("body{CURL_STATUS_MARKER}not-final\nrest{CURL_STATUS_MARKER}200");
    assert_eq!(
        parse_curl_output(output.as_bytes()),
        Ok((format!("body{CURL_STATUS_MARKER}not-final\nrest"), 200))
    );
    assert_eq!(
        parse_curl_output(b"body"),
        Err(WsfTicketTransportError::StatusMissing)
    );
    assert_eq!(
        parse_curl_output(format!("body{CURL_STATUS_MARKER}NaN").as_bytes()),
        Err(WsfTicketTransportError::StatusInvalid)
    );
    assert_eq!(
        parse_curl_output(format!("body{CURL_STATUS_MARKER}200.5").as_bytes()),
        Err(WsfTicketTransportError::StatusInvalid)
    );
}

/// confine ownership to one separator-free directory and four fixed files.
#[test]
fn scratch_layout_has_exact_owned_artifacts() {
    let nonce = [0x01u8; 16];
    let layout = ScratchLayout::from_nonce(Path::new("/tmp"), &nonce);
    let expected_directory = format!("{SCRATCH_PREFIX}{}", "01".repeat(16));
    assert_eq!(
        layout.directory.file_name().and_then(|name| name.to_str()),
        Some(expected_directory.as_str())
    );
    assert_eq!(
        layout
            .config_path
            .file_name()
            .and_then(|name| name.to_str()),
        Some(CONFIG_FILE_NAME)
    );
    assert_eq!(
        layout
            .header_path
            .file_name()
            .and_then(|name| name.to_str()),
        Some(HEADER_FILE_NAME)
    );
    assert_eq!(
        layout
            .stderr_path
            .file_name()
            .and_then(|name| name.to_str()),
        Some(STDERR_FILE_NAME)
    );
    assert_eq!(
        layout
            .stdout_path
            .file_name()
            .and_then(|name| name.to_str()),
        Some(STDOUT_FILE_NAME)
    );
    assert_eq!(
        layout.config_path.parent(),
        Some(layout.directory.as_path())
    );
    assert_eq!(
        layout.header_path.parent(),
        Some(layout.directory.as_path())
    );
    assert_eq!(
        layout.stderr_path.parent(),
        Some(layout.directory.as_path())
    );
    assert_eq!(
        layout.stdout_path.parent(),
        Some(layout.directory.as_path())
    );
    assert_eq!(CURL_EXECUTABLE, "/usr/bin/curl");
}

/// cover terminal, timeout, inspection, and overflow supervision branches.
#[test]
fn supervision_decisions_are_fail_closed() {
    assert_eq!(
        decide_wait(
            ChildObservation::Terminal,
            OutputObservation::WithinBudget,
            false,
        ),
        WaitDecision::ReturnTerminal
    );
    assert_eq!(
        decide_wait(
            ChildObservation::Terminal,
            OutputObservation::Overflow,
            false,
        ),
        WaitDecision::ReturnRequestFailed
    );
    assert_eq!(
        decide_wait(
            ChildObservation::Running,
            OutputObservation::WithinBudget,
            false,
        ),
        WaitDecision::Continue
    );
    assert_eq!(
        decide_wait(
            ChildObservation::Running,
            OutputObservation::WithinBudget,
            true,
        ),
        WaitDecision::KillThenRequestFailed
    );
    assert_eq!(
        decide_wait(
            ChildObservation::Running,
            OutputObservation::InspectFailed,
            false,
        ),
        WaitDecision::KillThenRequestFailed
    );
    assert_eq!(
        decide_wait(
            ChildObservation::InspectFailed,
            OutputObservation::WithinBudget,
            false,
        ),
        WaitDecision::KillThenRequestFailed
    );
}

/// cover bounded reap completion and unresolved custody decisions.
#[test]
fn reap_decisions_require_terminal_proof() {
    assert_eq!(
        decide_reap(ChildObservation::Terminal, false),
        ReapDecision::ReturnTerminal
    );
    assert_eq!(
        decide_reap(ChildObservation::Running, false),
        ReapDecision::Continue
    );
    assert_eq!(
        decide_reap(ChildObservation::Running, true),
        ReapDecision::ReturnCleanupFailed
    );
    assert_eq!(
        decide_reap(ChildObservation::InspectFailed, false),
        ReapDecision::ReturnCleanupFailed
    );
}

/// cover monitored output thresholds without creating files.
#[test]
fn output_length_classification_is_bounded() {
    assert_eq!(
        classify_output_length(Some(MAX_CAPTURE_BYTES as u64)),
        OutputObservation::WithinBudget
    );
    assert_eq!(
        classify_output_length(Some(MAX_CAPTURE_BYTES as u64 + 1)),
        OutputObservation::Overflow
    );
    assert_eq!(
        classify_output_length(None),
        OutputObservation::InspectFailed
    );
}

/// preserve cleanup precedence and poison unresolved ownership.
#[test]
fn cleanup_and_poisoning_precedence_is_closed() {
    assert_eq!(
        finalize_cleaned_request::<u8>(
            Err(WsfTicketTransportError::RequestFailed),
            Err(WsfTicketTransportError::CleanupFailed),
        ),
        Err(WsfTicketTransportError::CleanupFailed)
    );
    assert_eq!(finalize_cleaned_request(Ok(7_u8), Ok(())), Ok(7_u8));
    assert_eq!(decide_custody(false), CustodyDecision::CleanupScratch);
    assert_eq!(decide_custody(true), CustodyDecision::RetainScratch);
    assert!(!must_poison(
        Some(WsfTicketTransportError::RequestFailed),
        CustodyDecision::CleanupScratch,
    ));
    assert!(must_poison(None, CustodyDecision::RetainScratch,));
    assert!(must_poison(
        Some(WsfTicketTransportError::CleanupFailed),
        CustodyDecision::CleanupScratch,
    ));
}

/// retain scratch on every identity state instead of authorizing path cleanup.
#[test]
fn reconciliation_reports_frozen_custody_without_deleting_it() {
    assert_eq!(
        classify_scratch_identity(Some((7, 11)), Some((7, 11))),
        ScratchObservation::Matches
    );
    assert_eq!(
        classify_scratch_identity(Some((7, 11)), Some((7, 12))),
        ScratchObservation::Changed
    );
    assert_eq!(
        classify_scratch_identity(Some((7, 11)), None),
        ScratchObservation::Changed
    );
    assert_eq!(
        classify_scratch_identity(None, Some((7, 11))),
        ScratchObservation::Unavailable
    );
    assert_eq!(
        reconciliation_result(true, ScratchObservation::Matches),
        WsfTicketReconciliation::ChildRetained
    );
    assert_eq!(
        reconciliation_result(false, ScratchObservation::Absent),
        WsfTicketReconciliation::NoRetainedCustody
    );
    assert_eq!(
        reconciliation_result(false, ScratchObservation::Matches),
        WsfTicketReconciliation::ScratchRetained
    );
    assert_eq!(
        reconciliation_result(false, ScratchObservation::Changed),
        WsfTicketReconciliation::ScratchIdentityChanged
    );
    assert_eq!(
        reconciliation_result(false, ScratchObservation::Unavailable),
        WsfTicketReconciliation::ScratchIdentityUnavailable
    );
}
