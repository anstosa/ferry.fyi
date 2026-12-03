//! Validate and retain one immutable production SSR release directory.

use ferry_application::{
    contract::generated_backend_operations::BACKEND_OPERATIONS_MANIFEST_VERSION,
    http::browser_ssr_response::{MarkerSources, PreparedSsrMarkers},
    ssr::{
        marker_document::{
            PublicSsrMarkerDocuments, PublicSsrMarkerMode, compile_public_ssr_marker_documents,
        },
        protocol::SSR_RENDERER_PROTOCOL_VERSION,
        protocol::generated_renderer_contract::PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
        render_request::PreparedRenderTemplate,
    },
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    error::Error,
    fmt,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};

const CLIENT_INDEX: &str = "client/index.html";
const CLIENT_MANIFEST: &str = "client/.vite/manifest.json";
const RENDERER_ENTRY: &str = "ssr/entry-server.mjs";
const PROCESS_ENTRY: &str = "server/renderer-process.mjs";
const PROCESS_RECEIPT: &str = "server/renderer-process.json";
const MAX_TEMPLATE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_RENDERER_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROCESS_BYTES: u64 = 2 * 1024 * 1024;
const MAX_RECEIPT_BYTES: u64 = 64 * 1024;
const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;
const MAX_RELEASE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_MANIFEST_ENTRIES: usize = 4_096;
const MAX_MANIFEST_ASSETS: usize = 8_192;
const MAX_MANIFEST_REFERENCES: usize = 32_768;
const MAX_RELATIVE_PATH_BYTES: usize = 4_096;

/// Expose one fixed startup failure without paths, JSON, code or file metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RendererReleaseError;

impl fmt::Display for RendererReleaseError {
    /// Keep operator-visible failures independent of release contents and locations.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid local SSR renderer release")
    }
}

impl Error for RendererReleaseError {}

/// Byte identity for every artifact reachable by this renderer release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RendererReleaseBinding([u8; 32]);

impl RendererReleaseBinding {
    /// Return the stable lowercase token used for renderer readiness identity.
    pub(super) fn build_identity(self) -> String {
        let mut output = String::with_capacity(64);
        // encode every digest byte without allocating intermediate fragments
        for byte in self.0 {
            use fmt::Write as _;
            write!(&mut output, "{byte:02x}").expect("string formatting cannot fail");
        }
        output
    }
}

/// Exact executable paths and handshake identities for one supervised child.
pub(super) struct RendererLaunchBinding {
    pub process_entry: PathBuf,
    pub renderer_entry: PathBuf,
    pub build_identity: String,
    pub operation_manifest_version: &'static str,
}

/// Prepared template and marker documents bound to one held release directory.
pub(super) struct RendererRelease {
    root: File,
    binding: RendererReleaseBinding,
    template: PreparedRenderTemplate,
    markers: PublicSsrMarkerDocuments,
}

impl RendererRelease {
    /// Validate the complete release graph before retaining any runtime authority.
    pub(super) fn load(root: &Path) -> Result<Self, RendererReleaseError> {
        let root = open_absolute_directory(root).map_err(|_| RendererReleaseError)?;
        let validated = validate(&root).map_err(|_| RendererReleaseError)?;
        Ok(Self {
            root,
            binding: validated.binding,
            template: validated.template,
            markers: validated.markers,
        })
    }

    /// Compare this exact held directory against its startup byte binding.
    pub(super) fn verify_unchanged(&self) -> Result<(), RendererReleaseError> {
        let current = validate(&self.root).map_err(|_| RendererReleaseError)?;
        // a complete validation must still bind to the identical release graph
        if current.binding != self.binding {
            return Err(RendererReleaseError);
        }
        Ok(())
    }

    /// Borrow the pre-escaped renderer template owned by this release.
    pub(super) const fn template(&self) -> &PreparedRenderTemplate {
        &self.template
    }

    /// Prepare the four existing response owners from validated marker documents.
    pub(super) fn markers(&self) -> PreparedSsrMarkers<'_> {
        PreparedSsrMarkers::prepare(MarkerSources {
            callback: self.markers.document(PublicSsrMarkerMode::Callback),
            disabled: self.markers.document(PublicSsrMarkerMode::Disabled),
            failure: self.markers.document(PublicSsrMarkerMode::Failure),
            private: self.markers.document(PublicSsrMarkerMode::Private),
        })
    }

    /// Bind a child launch to the held directory, not its replaceable deployment name.
    pub(super) fn launch_binding(&self) -> RendererLaunchBinding {
        let held = self.held_root();
        RendererLaunchBinding {
            process_entry: held.join(PROCESS_ENTRY),
            renderer_entry: held.join(RENDERER_ENTRY),
            build_identity: self.binding.build_identity(),
            operation_manifest_version: BACKEND_OPERATIONS_MANIFEST_VERSION,
        }
    }

    /// Return the byte identity for comparison with a separately loaded restart.
    pub(super) const fn binding(&self) -> RendererReleaseBinding {
        self.binding
    }

    /// Give the static owner the same held client directory validated by this release.
    pub(super) fn client_assets_root(&self) -> PathBuf {
        self.held_root().join("client")
    }

    /// Address this retained directory from same-container child processes.
    fn held_root(&self) -> PathBuf {
        PathBuf::from(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.root.as_raw_fd()
        ))
    }
}

struct ValidatedRelease {
    binding: RendererReleaseBinding,
    template: PreparedRenderTemplate,
    markers: PublicSsrMarkerDocuments,
}

/// Validate core artifacts, the process receipt and every reachable browser asset.
fn validate(root: &File) -> Result<ValidatedRelease, ()> {
    let mut binding = BindingBuilder::new();
    let template_bytes = read_bound(root, CLIENT_INDEX, MAX_TEMPLATE_BYTES, &mut binding)?;
    let manifest_bytes = read_bound(root, CLIENT_MANIFEST, MAX_MANIFEST_BYTES, &mut binding)?;
    let _renderer = read_bound(root, RENDERER_ENTRY, MAX_RENDERER_BYTES, &mut binding)?;
    let process = read_bound(root, PROCESS_ENTRY, MAX_PROCESS_BYTES, &mut binding)?;
    let receipt = read_bound(root, PROCESS_RECEIPT, MAX_RECEIPT_BYTES, &mut binding)?;
    validate_process_receipt(&receipt, &process)?;

    let template_source = std::str::from_utf8(&template_bytes).map_err(|_| ())?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes).map_err(|_| ())?;
    let assets = manifest_assets(&manifest, template_source)?;
    // bind every reachable browser asset in deterministic relative-path order
    for asset in assets {
        let relative = format!("client/{asset}");
        let _bytes = read_bound(root, &relative, MAX_ASSET_BYTES, &mut binding)?;
    }
    let template = PreparedRenderTemplate::prepare(template_source).map_err(|_| ())?;
    let markers = compile_public_ssr_marker_documents(template_source).map_err(|_| ())?;
    Ok(ValidatedRelease {
        binding: binding.finish(),
        template,
        markers,
    })
}

/// Validate the generated wrapper receipt against Rust's exact handshake contract.
fn validate_process_receipt(receipt: &[u8], process: &[u8]) -> Result<(), ()> {
    let value: Value = serde_json::from_slice(receipt).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    let keys: BTreeSet<_> = object.keys().map(String::as_str).collect();
    let expected = BTreeSet::from([
        "artifactVersion",
        "operationManifestVersion",
        "processSha256",
        "protocolVersion",
    ]);
    // extra or missing fields mean the wrapper and supervisor contracts diverged
    if keys != expected
        || object.get("artifactVersion").and_then(Value::as_u64)
            != Some(u64::from(PUBLIC_SSR_RENDERER_ARTIFACT_VERSION))
        || object.get("protocolVersion").and_then(Value::as_u64)
            != Some(u64::from(SSR_RENDERER_PROTOCOL_VERSION))
        || object
            .get("operationManifestVersion")
            .and_then(Value::as_str)
            != Some(BACKEND_OPERATIONS_MANIFEST_VERSION)
    {
        return Err(());
    }
    let declared = object
        .get("processSha256")
        .and_then(Value::as_str)
        .and_then(decode_sha256)
        .ok_or(())?;
    let actual: [u8; 32] = Sha256::digest(process).into();
    // the process entry must be the exact bytes reviewed by its build receipt
    if declared != actual {
        return Err(());
    }
    Ok(())
}

/// Decode exactly one lowercase SHA-256 string without accepting alternate syntax.
fn decode_sha256(value: &str) -> Option<[u8; 32]> {
    let source = value.as_bytes();
    // require the build receipt's canonical lowercase width
    if source.len() != 64 || !source.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut output = [0; 32];
    // consume every complete hexadecimal pair exactly once
    for (index, pair) in source.chunks_exact(2).enumerate() {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        output[index] = high << 4 | low;
    }
    Some(output)
}

/// Accept only canonical lowercase hexadecimal digits.
const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// Resolve and validate the complete graph reachable from all browser entries.
fn manifest_assets(manifest: &Value, template: &str) -> Result<BTreeSet<String>, ()> {
    let entries = manifest.as_object().ok_or(())?;
    // bound both traversal state and JSON object complexity at admission
    if entries.is_empty() || entries.len() > MAX_MANIFEST_ENTRIES {
        return Err(());
    }
    let mut stack = Vec::new();
    // seed every declared browser entry before following its chunk edges
    for (key, entry) in entries {
        let object = entry.as_object().ok_or(())?;
        // isEntry, when present, must stay a boolean contract field
        if object
            .get("isEntry")
            .is_some_and(|value| !value.is_boolean())
        {
            return Err(());
        }
        if object.get("isEntry").and_then(Value::as_bool) == Some(true) {
            stack.push(key.as_str());
        }
    }
    if stack.is_empty() {
        return Err(());
    }
    validate_index_reference(entries, template)?;

    let mut visited = HashSet::new();
    let mut assets = BTreeSet::new();
    let mut references = 0_usize;
    // traverse cycles once while retaining deterministic output in the asset set
    while let Some(key) = stack.pop() {
        if !visited.insert(key) {
            continue;
        }
        let entry = entries.get(key).and_then(Value::as_object).ok_or(())?;
        add_asset_field(entry, "file", &mut assets)?;
        add_asset_array(entry, "css", &mut assets)?;
        add_asset_array(entry, "assets", &mut assets)?;
        for field in ["imports", "dynamicImports"] {
            let Some(values) = optional_array(entry, field)? else {
                continue;
            };
            // every edge must name another manifest entry
            for value in values {
                let target = value.as_str().ok_or(())?;
                if !entries.contains_key(target) {
                    return Err(());
                }
                references = references.checked_add(1).ok_or(())?;
                if references > MAX_MANIFEST_REFERENCES {
                    return Err(());
                }
                stack.push(target);
            }
        }
        if assets.len() > MAX_MANIFEST_ASSETS || visited.len() > MAX_MANIFEST_ENTRIES {
            return Err(());
        }
    }
    if assets.is_empty() {
        return Err(());
    }
    Ok(assets)
}

/// Require the deployed template to reference its exact client entry chunk.
fn validate_index_reference(entries: &Map<String, Value>, template: &str) -> Result<(), ()> {
    let index = entries
        .get("index.html")
        .and_then(Value::as_object)
        .ok_or(())?;
    if index.get("isEntry").and_then(Value::as_bool) != Some(true) {
        return Err(());
    }
    let file = index.get("file").and_then(Value::as_str).ok_or(())?;
    validate_relative(file)?;
    let double = [format!("src=\"/{file}\""), format!("href=\"/{file}\"")];
    let single = [format!("src='/{file}'"), format!("href='/{file}'")];
    // the release template and manifest must originate from the same client build
    if !double
        .iter()
        .chain(&single)
        .any(|needle| template.contains(needle))
    {
        return Err(());
    }
    Ok(())
}

/// Add one required manifest file field to the reachable asset set.
fn add_asset_field(
    entry: &Map<String, Value>,
    field: &str,
    assets: &mut BTreeSet<String>,
) -> Result<(), ()> {
    let path = entry.get(field).and_then(Value::as_str).ok_or(())?;
    validate_relative(path)?;
    assets.insert(path.to_owned());
    Ok(())
}

/// Add all optional CSS or auxiliary asset fields with strict string typing.
fn add_asset_array(
    entry: &Map<String, Value>,
    field: &str,
    assets: &mut BTreeSet<String>,
) -> Result<(), ()> {
    let Some(values) = optional_array(entry, field)? else {
        return Ok(());
    };
    // validate each path before retaining it for physical lookup
    for value in values {
        let path = value.as_str().ok_or(())?;
        validate_relative(path)?;
        assets.insert(path.to_owned());
    }
    Ok(())
}

/// Distinguish an absent manifest array from a malformed present field.
fn optional_array<'a>(
    entry: &'a Map<String, Value>,
    field: &str,
) -> Result<Option<&'a Vec<Value>>, ()> {
    match entry.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(values)) => Ok(Some(values)),
        Some(_) => Err(()),
    }
}

/// Refuse absolute, ambiguous, empty or parent-walking manifest paths.
fn validate_relative(path: &str) -> Result<(), ()> {
    if path.is_empty()
        || path.len() > MAX_RELATIVE_PATH_BYTES
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains(['\\', '\0'])
        || path
            .split('/')
            .any(|part| part.is_empty() || matches!(part, "." | ".."))
    {
        return Err(());
    }
    Ok(())
}

struct BindingBuilder {
    hasher: Sha256,
    total_bytes: u64,
}

impl BindingBuilder {
    /// Start a versioned digest so later formats cannot compare equal by accident.
    fn new() -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"ferry-ssr-release-v1\0");
        Self {
            hasher,
            total_bytes: 0,
        }
    }

    /// Bind a named file and its complete bytes under the total release limit.
    fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), ()> {
        self.total_bytes = self.total_bytes.checked_add(bytes.len() as u64).ok_or(())?;
        if self.total_bytes > MAX_RELEASE_BYTES {
            return Err(());
        }
        self.hasher.update((path.len() as u64).to_be_bytes());
        self.hasher.update(path.as_bytes());
        self.hasher.update((bytes.len() as u64).to_be_bytes());
        self.hasher.update(Sha256::digest(bytes));
        Ok(())
    }

    /// Finish the exact release byte identity.
    fn finish(self) -> RendererReleaseBinding {
        RendererReleaseBinding(self.hasher.finalize().into())
    }
}

/// Read one regular file from the held root and bind its complete stable bytes.
fn read_bound(
    root: &File,
    relative: &str,
    maximum: u64,
    binding: &mut BindingBuilder,
) -> Result<Vec<u8>, ()> {
    validate_relative(relative)?;
    let handle = open_relative(root, relative, false).map_err(|_| ())?;
    let before = handle.metadata().map_err(|_| ())?;
    if !before.is_file() || before.len() > maximum {
        return Err(());
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    File::open(held_path(&handle))
        .map_err(|_| ())?
        .take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    let after = handle.metadata().map_err(|_| ())?;
    // reject truncation, growth or writes observed during the bounded read
    if bytes.len() as u64 != before.len()
        || bytes.len() as u64 > maximum
        || file_version(&before) != file_version(&after)
    {
        return Err(());
    }
    binding.add(relative, &bytes)?;
    Ok(bytes)
}

/// Capture metadata fields that change when the held inode is rewritten.
fn file_version(metadata: &std::fs::Metadata) -> (u64, u64, i64, i64, i64, i64) {
    (
        metadata.dev(),
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    )
}

/// Open an absolute directory one nofollow component at a time.
fn open_absolute_directory(path: &Path) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut current = inspect(Path::new("/"), true)?;
    let mut count = 0_usize;
    // reject symlinks in every configured ancestor, not only the final directory
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(part) => {
                current = inspect(&held_path(&current).join(part), true)?;
                count += 1;
            }
            _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
        }
    }
    if count == 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    Ok(current)
}

/// Open one validated relative path beneath an already held directory.
fn open_relative(root: &File, relative: &str, directory: bool) -> io::Result<File> {
    validate_relative(relative).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let parts: Vec<_> = relative.split('/').collect();
    let mut current = root.try_clone()?;
    // every intermediate component must remain a real directory without symlinks
    for (index, part) in parts.iter().enumerate() {
        let needs_directory = index + 1 < parts.len() || directory;
        current = inspect(&held_path(&current).join(part), needs_directory)?;
    }
    Ok(current)
}

/// Inspect a filesystem identity without following its final symlink.
fn inspect(path: &Path, directory: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(
            libc::O_PATH | libc::O_NOFOLLOW | if directory { libc::O_DIRECTORY } else { 0 },
        )
        .open(path)
}

/// Address only a file identity already held by this process.
fn held_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};

    struct TemporaryRelease(PathBuf);

    impl Drop for TemporaryRelease {
        /// Remove only the uniquely created test release.
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Build one complete minimal release using the production receipt format.
    fn release() -> TemporaryRelease {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("test clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ferry-renderer-release-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("client/.vite")).expect("manifest directory");
        fs::create_dir_all(root.join("client/assets")).expect("asset directory");
        fs::create_dir_all(root.join("ssr")).expect("renderer directory");
        fs::create_dir_all(root.join("server")).expect("process directory");
        fs::write(
            root.join(CLIENT_INDEX),
            "<html><head></head><body><div id=\"root\"></div><script src=\"/assets/main.js\"></script></body></html>",
        )
        .expect("template");
        fs::write(
            root.join(CLIENT_MANIFEST),
            r#"{"index.html":{"file":"assets/main.js","isEntry":true}}"#,
        )
        .expect("manifest");
        fs::write(root.join("client/assets/main.js"), "client").expect("client asset");
        fs::write(root.join(RENDERER_ENTRY), "export const artifactVersion=1;").expect("renderer");
        let process = b"process";
        fs::write(root.join(PROCESS_ENTRY), process).expect("process");
        let digest = RendererReleaseBinding(Sha256::digest(process).into()).build_identity();
        fs::write(
            root.join(PROCESS_RECEIPT),
            format!(
                r#"{{"artifactVersion":{},"operationManifestVersion":"{}","processSha256":"{}","protocolVersion":{}}}"#,
                PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
                BACKEND_OPERATIONS_MANIFEST_VERSION,
                digest,
                SSR_RENDERER_PROTOCOL_VERSION
            ),
        )
        .expect("receipt");
        TemporaryRelease(root)
    }

    /// Bind every artifact, retain held execution paths and detect later rewrites.
    #[test]
    fn validates_one_release_and_rejects_mutation() {
        let temporary = release();
        let release = RendererRelease::load(&temporary.0).expect("valid release");
        release.verify_unchanged().expect("unchanged release");
        let launch = release.launch_binding();
        assert!(launch.process_entry.ends_with(PROCESS_ENTRY));
        assert!(launch.renderer_entry.ends_with(RENDERER_ENTRY));
        assert!(release.client_assets_root().ends_with("client"));
        let markers = release.markers();
        let _ = (release.template(), markers);
        fs::write(temporary.0.join("client/assets/main.js"), "changed").expect("mutated asset");
        assert_eq!(release.verify_unchanged(), Err(RendererReleaseError));
    }

    /// Refuse traversal syntax and a receipt for different process bytes.
    #[test]
    fn refuses_unsafe_graph_and_process_mismatch() {
        assert_eq!(validate_relative("../entry.js"), Err(()));
        let temporary = release();
        fs::write(temporary.0.join(PROCESS_ENTRY), "different process").expect("changed process");
        assert!(RendererRelease::load(&temporary.0).is_err());
    }
}
