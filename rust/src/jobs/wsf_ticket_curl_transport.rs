//! execute the fixed Wave2Go curl request behind an unactivated production boundary.
//!
//! this module is included in the source-only graph, but no production constructor or
//! provider invocation is admitted until the physical gates pass. request secrets live in a private curl config rather than argv,
//! retained bytes and direct-child waits are bounded. the header artifact is monitored during
//! execution, but activation still requires a filesystem quota because std cannot impose a hard
//! per-file limit on curl's own write between polls. activation also requires admitted executable
//! provenance and a physical cleanup owner that can atomically remove a directory by identity.
//! source reconciliation reaps a retained child and reports frozen scratch custody without
//! deleting it. dropping a poisoned owner before that physical handoff is not admitted.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

use super::wsf_ticket_provider::{
    WsfTicketRequest, WsfTicketResponse, WsfTicketTransport, WsfTicketTransportError,
};

const CURL_EXECUTABLE: &str = "/usr/bin/curl";
const CURL_STATUS_MARKER: &str = "__FERRY_FYI_CURL_STATUS__:";
const CURL_WRITE_OUT: &str = "__FERRY_FYI_CURL_STATUS__:%{http_code}";
const SCRATCH_PARENT: &str = "/tmp";
const SCRATCH_PREFIX: &str = "ferry-fyi-wave2go-";
const CONFIG_FILE_NAME: &str = "request.cfg";
const HEADER_FILE_NAME: &str = "headers.txt";
const STDERR_FILE_NAME: &str = "stderr.txt";
const STDOUT_FILE_NAME: &str = "stdout.txt";
const MAX_CAPTURE_BYTES: usize = 10 * 1024 * 1024;
const MAX_PRIVATE_CONFIG_BYTES: usize = 128 * 1024;
const SCRATCH_ATTEMPTS: usize = 4;
const CHILD_POLL_INTERVAL: Duration = Duration::from_millis(2);
const CHILD_TIMEOUT_GRACE: Duration = Duration::from_secs(2);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(1);

#[cfg(target_os = "linux")]
const DIRECTORY_OPEN_FLAGS: i32 = 0o200000 | 0o400000;

/// report whether poisoned subprocess and scratch custody can leave this owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum WsfTicketReconciliation {
    NoRetainedCustody,
    ChildRetained,
    ScratchRetained,
    ScratchIdentityChanged,
    ScratchIdentityUnavailable,
}

/// own the closed Wave2Go curl execution boundary.
pub struct WsfTicketCurlTransport {
    poisoned: bool,
    unresolved_child: Option<Child>,
    unresolved_scratch: Option<ScratchLayout>,
}

impl WsfTicketCurlTransport {
    /// construct the fixed transport without probing or spawning curl.
    pub const fn new() -> Self {
        Self {
            poisoned: false,
            unresolved_child: None,
            unresolved_scratch: None,
        }
    }

    /// reap an exact retained child without deleting namespace-bound scratch by path.
    pub fn reconcile_poisoned(&mut self) -> WsfTicketReconciliation {
        // exact child custody must settle before any scratch observation
        if let Some(mut child) = self.unresolved_child.take()
            && kill_and_reap(&mut child, Instant::now() + CLEANUP_TIMEOUT).is_err()
        {
            self.unresolved_child = Some(child);
            return WsfTicketReconciliation::ChildRetained;
        }
        let scratch = self
            .unresolved_scratch
            .as_ref()
            .map_or(ScratchObservation::Absent, ScratchLayout::observe_identity);
        reconciliation_result(false, scratch)
    }
}

impl Default for WsfTicketCurlTransport {
    /// construct the fixed transport without side effects.
    fn default() -> Self {
        Self::new()
    }
}

impl WsfTicketTransport for WsfTicketCurlTransport {
    /// execute one typed request and remove only its exact owned artifacts.
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError> {
        // unresolved prior custody permanently closes this transport instance
        if self.poisoned {
            return Err(WsfTicketTransportError::CleanupFailed);
        }
        let layout = match allocate_scratch() {
            Ok(layout) => layout,
            Err(ScratchAllocationError::NoCustody) => {
                // local ownership failure closes this instance without a cleanup target
                self.poisoned = true;
                return Err(WsfTicketTransportError::CleanupFailed);
            }
            Err(ScratchAllocationError::Retained(layout)) => {
                // a created directory remains owned when descriptor binding cannot finish
                self.unresolved_scratch = Some(*layout);
                self.poisoned = true;
                return Err(WsfTicketTransportError::CleanupFailed);
            }
        };
        let result = execute_request(self, &layout, &request);
        match decide_custody(self.unresolved_child.is_some()) {
            CustodyDecision::RetainScratch => {
                self.unresolved_scratch = Some(layout);
                self.poisoned = true;
                return Err(WsfTicketTransportError::CleanupFailed);
            }
            CustodyDecision::CleanupScratch => {}
        }
        let cleanup = cleanup_scratch(&layout);
        // failed exact cleanup retains the remaining path custody in this owner
        if cleanup.is_err() {
            self.unresolved_scratch = Some(layout);
            self.poisoned = true;
            return finalize_cleaned_request(result, cleanup);
        }
        let result = finalize_cleaned_request(result, cleanup);
        // cleanup failure permanently closes this transport instance
        if must_poison(
            result.as_ref().err().copied(),
            CustodyDecision::CleanupScratch,
        ) {
            self.poisoned = true;
        }
        result
    }
}

struct RequestMetadata<'a> {
    accept: &'a str,
    accept_language: &'a str,
    cookie: Option<&'a str>,
    follows_redirects: bool,
    referer: Option<&'a str>,
    timeout_seconds: u16,
    url: &'a str,
    user_agent: &'a str,
}

impl<'a> RequestMetadata<'a> {
    /// copy only closed getters from one typed provider request.
    fn from_request(request: &'a WsfTicketRequest) -> Result<Self, WsfTicketTransportError> {
        // the transport only implements the source get contract
        if request.method() != "GET" {
            return Err(WsfTicketTransportError::RequestFailed);
        }
        Ok(Self {
            accept: request.accept(),
            accept_language: request.accept_language(),
            cookie: request.cookie(),
            follows_redirects: request.follows_redirects(),
            referer: request.referer(),
            timeout_seconds: request.timeout_seconds(),
            url: request.url(),
            user_agent: request.user_agent(),
        })
    }
}

struct ScratchLayout {
    config_path: PathBuf,
    directory: PathBuf,
    header_path: PathBuf,
    stderr_path: PathBuf,
    stdout_path: PathBuf,
    directory_handle: Option<File>,
}

impl ScratchLayout {
    /// derive exact owned paths from one process-private random nonce.
    fn from_nonce(parent: &Path, nonce: &[u8; 16]) -> Self {
        let mut name = String::with_capacity(SCRATCH_PREFIX.len() + nonce.len() * 2);
        name.push_str(SCRATCH_PREFIX);
        // lowercase hex prevents separators or platform path syntax
        for byte in nonce {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            name.push(char::from(HEX[usize::from(byte >> 4)]));
            name.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        let directory = parent.join(name);
        Self {
            config_path: directory.join(CONFIG_FILE_NAME),
            header_path: directory.join(HEADER_FILE_NAME),
            stderr_path: directory.join(STDERR_FILE_NAME),
            stdout_path: directory.join(STDOUT_FILE_NAME),
            directory,
            directory_handle: None,
        }
    }

    /// bind the allocated directory to one held kernel object before admitting child work.
    #[cfg(target_os = "linux")]
    fn bind_directory(mut self) -> Result<Self, Box<Self>> {
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY_OPEN_FLAGS)
            .open(&self.directory);
        // retaining the path is mandatory when exact descriptor binding fails
        match handle {
            Ok(handle) => {
                self.directory_handle = Some(handle);
                Ok(self)
            }
            Err(_) => Err(Box::new(self)),
        }
    }

    /// compare the current path to the held directory without authorizing deletion.
    #[cfg(unix)]
    fn observe_identity(&self) -> ScratchObservation {
        let Some(handle) = self.directory_handle.as_ref() else {
            return ScratchObservation::Unavailable;
        };
        let held = handle.metadata();
        let current = fs::symlink_metadata(&self.directory);
        match (held, current) {
            (Ok(held), Ok(current)) if !current.file_type().is_symlink() => {
                classify_scratch_identity(
                    Some((held.dev(), held.ino())),
                    Some((current.dev(), current.ino())),
                )
            }
            (Ok(_), Ok(_)) => ScratchObservation::Changed,
            (Ok(_), Err(error)) if error.kind() == ErrorKind::NotFound => {
                ScratchObservation::Changed
            }
            _ => ScratchObservation::Unavailable,
        }
    }

    /// reject reconciliation on platforms without a held Unix directory identity.
    #[cfg(not(unix))]
    fn observe_identity(&self) -> ScratchObservation {
        ScratchObservation::Unavailable
    }

    /// return every curl-written artifact monitored during execution.
    fn output_paths(&self) -> [&Path; 3] {
        [&self.stdout_path, &self.stderr_path, &self.header_path]
    }
}

struct CurlCommandSpec {
    arguments: Vec<OsString>,
    private_config: Vec<u8>,
}

struct PreparedOutputFiles {
    stderr: File,
    stdout: File,
}

/// execute one request within an already-owned scratch directory.
fn execute_request(
    transport: &mut WsfTicketCurlTransport,
    layout: &ScratchLayout,
    request: &WsfTicketRequest,
) -> Result<WsfTicketResponse, WsfTicketTransportError> {
    let metadata = RequestMetadata::from_request(request)?;
    let spec = build_command_spec(layout, metadata)?;
    let outputs = prepare_private_files(layout, &spec.private_config)?;
    let stdout = execute_command(transport, layout, &spec, outputs, request.timeout_seconds())?;
    let (body, status) = parse_curl_output(&stdout)?;
    let headers = read_file_bounded(&layout.header_path)?;
    Ok(WsfTicketResponse {
        body,
        headers: String::from_utf8_lossy(&headers).into_owned(),
        status,
    })
}

/// build the exact source curl options with private values outside argv.
fn build_command_spec(
    layout: &ScratchLayout,
    metadata: RequestMetadata<'_>,
) -> Result<CurlCommandSpec, WsfTicketTransportError> {
    let header_path = layout
        .header_path
        .to_str()
        .ok_or(WsfTicketTransportError::RequestFailed)?;
    let config_path = layout
        .config_path
        .to_str()
        .ok_or(WsfTicketTransportError::RequestFailed)?;
    let mut arguments = vec![
        OsString::from("--disable"),
        OsString::from("--silent"),
        OsString::from("--show-error"),
    ];
    // preserve the fixed redirect policy from the typed request
    if metadata.follows_redirects {
        arguments.push(OsString::from("--location"));
    } else {
        return Err(WsfTicketTransportError::RequestFailed);
    }
    arguments.extend([
        OsString::from("--max-time"),
        OsString::from(metadata.timeout_seconds.to_string()),
        OsString::from("--dump-header"),
        OsString::from(header_path),
        OsString::from("--output"),
        OsString::from("-"),
        OsString::from("--write-out"),
        OsString::from(CURL_WRITE_OUT),
        OsString::from("--config"),
        OsString::from(config_path),
    ]);

    let mut private_config = Vec::with_capacity(2048);
    push_config_option(&mut private_config, "user-agent", metadata.user_agent)?;
    push_config_option(
        &mut private_config,
        "header",
        &format!("Accept: {}", metadata.accept),
    )?;
    push_config_option(
        &mut private_config,
        "header",
        &format!("Accept-Language: {}", metadata.accept_language),
    )?;
    // ticket requests carry the source session cookie
    if let Some(cookie) = metadata.cookie {
        push_config_option(&mut private_config, "header", &format!("Cookie: {cookie}"))?;
    }
    // ticket requests carry the fixed landing referer
    if let Some(referer) = metadata.referer {
        push_config_option(
            &mut private_config,
            "header",
            &format!("Referer: {referer}"),
        )?;
    }
    push_config_option(&mut private_config, "url", metadata.url)?;
    // reject unexpected growth before the private file is created
    if private_config.len() > MAX_PRIVATE_CONFIG_BYTES {
        return Err(WsfTicketTransportError::RequestFailed);
    }
    Ok(CurlCommandSpec {
        arguments,
        private_config,
    })
}

/// append one injection-safe curl config option.
fn push_config_option(
    output: &mut Vec<u8>,
    name: &str,
    value: &str,
) -> Result<(), WsfTicketTransportError> {
    // curl config lines cannot safely preserve control characters
    if value
        .bytes()
        .any(|byte| matches!(byte, b'\0' | b'\r' | b'\n'))
    {
        return Err(WsfTicketTransportError::RequestFailed);
    }
    output.extend_from_slice(name.as_bytes());
    output.extend_from_slice(b" = \"");
    // curl double-quoted config values escape only delimiters here
    for byte in value.bytes() {
        // quote and slash require a config escape
        if matches!(byte, b'"' | b'\\') {
            output.push(b'\\');
        }
        output.push(byte);
    }
    output.extend_from_slice(b"\"\n");
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OutputObservation {
    WithinBudget,
    Overflow,
    InspectFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChildObservation {
    Terminal,
    Running,
    InspectFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WaitDecision {
    ReturnTerminal,
    ReturnRequestFailed,
    Continue,
    KillThenRequestFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReapDecision {
    ReturnTerminal,
    Continue,
    ReturnCleanupFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CustodyDecision {
    CleanupScratch,
    RetainScratch,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ScratchObservation {
    Absent,
    Matches,
    Changed,
    Unavailable,
}

enum ScratchAllocationError {
    NoCustody,
    Retained(Box<ScratchLayout>),
}

/// compare only opaque filesystem coordinates from held and current objects.
fn classify_scratch_identity(
    held: Option<(u64, u64)>,
    current: Option<(u64, u64)>,
) -> ScratchObservation {
    match (held, current) {
        (Some(held), Some(current)) if held == current => ScratchObservation::Matches,
        (Some(_), Some(_)) | (Some(_), None) => ScratchObservation::Changed,
        _ => ScratchObservation::Unavailable,
    }
}

/// project retained custody without treating observation as cleanup authority.
fn reconciliation_result(
    child_retained: bool,
    scratch: ScratchObservation,
) -> WsfTicketReconciliation {
    // a child blocks every later scratch action
    if child_retained {
        return WsfTicketReconciliation::ChildRetained;
    }
    match scratch {
        ScratchObservation::Absent => WsfTicketReconciliation::NoRetainedCustody,
        ScratchObservation::Matches => WsfTicketReconciliation::ScratchRetained,
        ScratchObservation::Changed => WsfTicketReconciliation::ScratchIdentityChanged,
        ScratchObservation::Unavailable => WsfTicketReconciliation::ScratchIdentityUnavailable,
    }
}

/// preserve request errors unless exact scratch cleanup fails.
fn finalize_cleaned_request<T>(
    request: Result<T, WsfTicketTransportError>,
    cleanup: Result<(), WsfTicketTransportError>,
) -> Result<T, WsfTicketTransportError> {
    match cleanup {
        Ok(()) => request,
        Err(_) => Err(WsfTicketTransportError::CleanupFailed),
    }
}

/// classify whether this transport owner must remain fail-closed.
fn must_poison(error: Option<WsfTicketTransportError>, custody: CustodyDecision) -> bool {
    custody == CustodyDecision::RetainScratch
        || error == Some(WsfTicketTransportError::CleanupFailed)
}

/// execute the fixed direct child with monitored files and deadlines.
fn execute_command(
    transport: &mut WsfTicketCurlTransport,
    layout: &ScratchLayout,
    spec: &CurlCommandSpec,
    outputs: PreparedOutputFiles,
    timeout_seconds: u16,
) -> Result<Vec<u8>, WsfTicketTransportError> {
    let mut command = Command::new(CURL_EXECUTABLE);
    command
        .args(&spec.arguments)
        .current_dir(&layout.directory)
        .stdin(Stdio::null())
        .stdout(Stdio::from(outputs.stdout))
        .stderr(Stdio::from(outputs.stderr));
    let mut child = command
        .spawn()
        .map_err(|_| WsfTicketTransportError::RequestFailed)?;
    let deadline =
        Instant::now() + Duration::from_secs(u64::from(timeout_seconds)) + CHILD_TIMEOUT_GRACE;
    let status = match wait_for_child(&mut child, &layout.output_paths(), deadline) {
        Ok(status) => status,
        Err(WsfTicketTransportError::CleanupFailed) => {
            transport.unresolved_child = Some(child);
            return Err(WsfTicketTransportError::CleanupFailed);
        }
        Err(error) => return Err(error),
    };
    let stdout = read_file_bounded(&layout.stdout_path)?;
    let _stderr = read_file_bounded(&layout.stderr_path)?;
    // a nonzero curl status preserves the source request-failure category
    if !status.success() {
        return Err(WsfTicketTransportError::RequestFailed);
    }
    Ok(stdout)
}

/// bounded-poll the exact direct child and kill it at the request deadline.
fn wait_for_child(
    child: &mut Child,
    output_paths: &[&Path],
    deadline: Instant,
) -> Result<ExitStatus, WsfTicketTransportError> {
    // polling retains an enforceable deadline around the blocking-free wait
    loop {
        let (child_observation, status) = match child.try_wait() {
            Ok(Some(status)) => (ChildObservation::Terminal, Some(status)),
            Ok(None) => (ChildObservation::Running, None),
            Err(_) => (ChildObservation::InspectFailed, None),
        };
        let outputs = observe_outputs(output_paths);
        let expired = Instant::now() >= deadline;
        match decide_wait(child_observation, outputs, expired) {
            WaitDecision::ReturnTerminal => {
                return status.ok_or(WsfTicketTransportError::CleanupFailed);
            }
            WaitDecision::ReturnRequestFailed => {
                return Err(WsfTicketTransportError::RequestFailed);
            }
            WaitDecision::Continue => thread::sleep(CHILD_POLL_INTERVAL),
            WaitDecision::KillThenRequestFailed => {
                // the request category is safe only after exact reap
                match kill_and_reap(child, Instant::now() + CLEANUP_TIMEOUT) {
                    Ok(_) => return Err(WsfTicketTransportError::RequestFailed),
                    Err(_) => return Err(WsfTicketTransportError::CleanupFailed),
                }
            }
        }
    }
}

/// classify one child poll without performing process effects.
fn decide_wait(child: ChildObservation, outputs: OutputObservation, expired: bool) -> WaitDecision {
    match (child, outputs, expired) {
        (ChildObservation::Terminal, OutputObservation::WithinBudget, _) => {
            WaitDecision::ReturnTerminal
        }
        (ChildObservation::Terminal, _, _) => WaitDecision::ReturnRequestFailed,
        (ChildObservation::Running, OutputObservation::WithinBudget, false) => {
            WaitDecision::Continue
        }
        _ => WaitDecision::KillThenRequestFailed,
    }
}

/// inspect every curl-written artifact without retaining its bytes.
fn observe_outputs(paths: &[&Path]) -> OutputObservation {
    // every output file must remain observable under the monitored budget
    for path in paths {
        let length = fs::metadata(path).map(|metadata| metadata.len());
        let observation = classify_output_length(length.ok());
        // the first failed output observation terminates the request
        if observation != OutputObservation::WithinBudget {
            return observation;
        }
    }
    OutputObservation::WithinBudget
}

/// classify one observed output length under the retained-byte budget.
fn classify_output_length(length: Option<u64>) -> OutputObservation {
    match length {
        Some(length) if length <= MAX_CAPTURE_BYTES as u64 => OutputObservation::WithinBudget,
        Some(_) => OutputObservation::Overflow,
        None => OutputObservation::InspectFailed,
    }
}

/// select scratch ownership after direct-child supervision.
fn decide_custody(has_unresolved_child: bool) -> CustodyDecision {
    // unresolved child custody forbids artifact removal
    if has_unresolved_child {
        CustodyDecision::RetainScratch
    } else {
        CustodyDecision::CleanupScratch
    }
}

/// kill and bounded-reap only the exact direct child.
fn kill_and_reap(
    child: &mut Child,
    deadline: Instant,
) -> Result<ExitStatus, WsfTicketTransportError> {
    // an already-exited child still needs its exact wait status
    if let Some(status) = child
        .try_wait()
        .map_err(|_| WsfTicketTransportError::CleanupFailed)?
    {
        return Ok(status);
    }
    // a raced terminal child is accepted only after exact status proof
    if child.kill().is_err() {
        return child
            .try_wait()
            .ok()
            .flatten()
            .ok_or(WsfTicketTransportError::CleanupFailed);
    }
    // bounded polling proves direct-child reap without scanning processes
    loop {
        let (observation, status) = match child.try_wait() {
            Ok(Some(status)) => (ChildObservation::Terminal, Some(status)),
            Ok(None) => (ChildObservation::Running, None),
            Err(_) => (ChildObservation::InspectFailed, None),
        };
        match decide_reap(observation, Instant::now() >= deadline) {
            ReapDecision::ReturnTerminal => {
                return status.ok_or(WsfTicketTransportError::CleanupFailed);
            }
            ReapDecision::Continue => thread::sleep(CHILD_POLL_INTERVAL),
            ReapDecision::ReturnCleanupFailed => {
                return Err(WsfTicketTransportError::CleanupFailed);
            }
        }
    }
}

/// classify one post-kill poll without performing process effects.
fn decide_reap(child: ChildObservation, expired: bool) -> ReapDecision {
    match (child, expired) {
        (ChildObservation::Terminal, _) => ReapDecision::ReturnTerminal,
        (ChildObservation::Running, false) => ReapDecision::Continue,
        _ => ReapDecision::ReturnCleanupFailed,
    }
}

/// parse the final marker and typed http status from bounded stdout.
fn parse_curl_output(stdout: &[u8]) -> Result<(String, u16), WsfTicketTransportError> {
    let marker = CURL_STATUS_MARKER.as_bytes();
    let marker_index = stdout
        .windows(marker.len())
        .rposition(|candidate| candidate == marker)
        .ok_or(WsfTicketTransportError::StatusMissing)?;
    let status_bytes = &stdout[marker_index + marker.len()..];
    let status_text = std::str::from_utf8(status_bytes)
        .map_err(|_| WsfTicketTransportError::StatusInvalid)?
        .trim();
    // javascript number conversion maps the source's empty suffix to zero
    let status = if status_text.is_empty() {
        0
    } else {
        let parsed = status_text
            .parse::<f64>()
            .map_err(|_| WsfTicketTransportError::StatusInvalid)?;
        // the typed response cannot represent nonintegral or out-of-range numbers
        if !parsed.is_finite()
            || parsed.fract() != 0.0
            || parsed < 0.0
            || parsed > f64::from(u16::MAX)
        {
            return Err(WsfTicketTransportError::StatusInvalid);
        }
        parsed as u16
    };
    Ok((
        String::from_utf8_lossy(&stdout[..marker_index]).into_owned(),
        status,
    ))
}

/// read one exact owned file under the source capture budget.
fn read_file_bounded(path: &Path) -> Result<Vec<u8>, WsfTicketTransportError> {
    let mut file = File::open(path).map_err(|_| WsfTicketTransportError::RequestFailed)?;
    let mut bytes = Vec::with_capacity(8192);
    Read::by_ref(&mut file)
        .take((MAX_CAPTURE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| WsfTicketTransportError::RequestFailed)?;
    // the extra sentinel byte detects final growth beyond the read budget
    if bytes.len() > MAX_CAPTURE_BYTES {
        return Err(WsfTicketTransportError::RequestFailed);
    }
    Ok(bytes)
}

/// allocate one random process-owned scratch directory.
#[cfg(target_os = "linux")]
fn allocate_scratch() -> Result<ScratchLayout, ScratchAllocationError> {
    // collisions are retried without adopting any preexisting path
    for _ in 0..SCRATCH_ATTEMPTS {
        let nonce = random_nonce().map_err(|_| ScratchAllocationError::NoCustody)?;
        let layout = ScratchLayout::from_nonce(Path::new(SCRATCH_PARENT), &nonce);
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(&layout.directory) {
            Ok(()) => {
                return layout
                    .bind_directory()
                    .map_err(ScratchAllocationError::Retained);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(ScratchAllocationError::NoCustody),
        }
    }
    Err(ScratchAllocationError::NoCustody)
}

/// reject production on platforms without enforceable unix file modes.
#[cfg(not(target_os = "linux"))]
fn allocate_scratch() -> Result<ScratchLayout, ScratchAllocationError> {
    Err(ScratchAllocationError::NoCustody)
}

/// obtain one nonce from the operating system random device.
fn random_nonce() -> Result<[u8; 16], WsfTicketTransportError> {
    let mut nonce = [0_u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut nonce))
        .map_err(|_| WsfTicketTransportError::CleanupFailed)?;
    Ok(nonce)
}

/// create exact private files and persist only the bounded curl config.
#[cfg(unix)]
fn prepare_private_files(
    layout: &ScratchLayout,
    config: &[u8],
) -> Result<PreparedOutputFiles, WsfTicketTransportError> {
    let mut config_file = create_private_file(&layout.config_path)?;
    config_file
        .write_all(config)
        .and_then(|()| config_file.flush())
        .map_err(|_| WsfTicketTransportError::RequestFailed)?;
    drop(config_file);
    drop(create_private_file(&layout.header_path)?);
    let stderr = create_private_file(&layout.stderr_path)?;
    let stdout = create_private_file(&layout.stdout_path)?;
    Ok(PreparedOutputFiles { stderr, stdout })
}

/// reject production on platforms without enforceable unix file modes.
#[cfg(not(unix))]
fn prepare_private_files(
    _layout: &ScratchLayout,
    _config: &[u8],
) -> Result<PreparedOutputFiles, WsfTicketTransportError> {
    Err(WsfTicketTransportError::RequestFailed)
}

/// create one nonexisting owner-only regular file.
#[cfg(unix)]
fn create_private_file(path: &Path) -> Result<File, WsfTicketTransportError> {
    OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| WsfTicketTransportError::RequestFailed)
}

/// remove only the exact files and directory allocated by this request.
fn cleanup_scratch(layout: &ScratchLayout) -> Result<(), WsfTicketTransportError> {
    let mut failed = false;
    // every fixed artifact is attempted even after an earlier cleanup error
    for path in [
        &layout.config_path,
        &layout.header_path,
        &layout.stderr_path,
        &layout.stdout_path,
    ] {
        // missing exact files need no further cleanup
        if let Err(error) = fs::remove_file(path) {
            // only a real removal failure poisons cleanup
            if error.kind() != ErrorKind::NotFound {
                failed = true;
            }
        }
    }
    // remove_dir refuses unknown artifacts instead of recursively deleting them
    if let Err(error) = fs::remove_dir(&layout.directory) {
        // only a real removal failure poisons cleanup
        if error.kind() != ErrorKind::NotFound {
            failed = true;
        }
    }
    // any incomplete exact cleanup is terminal
    if failed {
        return Err(WsfTicketTransportError::CleanupFailed);
    }
    Ok(())
}

#[cfg(test)]
#[path = "wsf_ticket_curl_transport_tests.rs"]
mod tests;
