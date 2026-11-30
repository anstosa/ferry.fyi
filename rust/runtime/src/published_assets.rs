//! Hold a published Linux release directory and stream only regular files from it.

use super::{DeliveryBody, InvalidOutput, Output, buffered_body};
use bytes::Bytes;
use ferry_application::http::{
    static_asset::FileRead,
    static_asset_lookup::{AssetStat, PublishedAssetStore},
    static_asset_output::StaticAssetSink,
};
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Frame;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};
use tokio::io::AsyncReadExt;

const CHUNK_BYTES: usize = 16 * 1024;
const MAX_POLICY_BYTES: u64 = 512 * 1024;

pub(super) struct Assets(File);

impl Assets {
    /// Bind this process to the configured release directory identity.
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        // a final slash must not bypass the nofollow check on the root
        let root: PathBuf = root.components().collect();
        inspect(&root, true)
            .map(Self)
            .map_err(|_| io::Error::other("invalid local published asset directory"))
    }

    /// Test one canonical policy location without following alternate symlinks.
    pub(super) fn has_policy(&self, path: &'static str) -> bool {
        matches!(self.stat(path), Ok(AssetStat::File { .. }))
    }

    /// Buffer a bounded policy document for the shared document owner.
    pub(super) fn read_policy(&self, path: &'static str) -> io::Result<Vec<u8>> {
        let AssetStat::File {
            byte_count, source, ..
        } = self.stat(path)?
        else {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        };
        // protect the synchronous document port from malformed release files
        if byte_count > MAX_POLICY_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut bytes = Vec::with_capacity(byte_count as usize);
        source.take(MAX_POLICY_BYTES + 1).read_to_end(&mut bytes)?;
        // a mutable release must not bypass the checked maximum by changing after its stat
        if bytes.len() as u64 > MAX_POLICY_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(bytes)
    }
}

/// Match Node's file Date rounding, including ties toward positive infinity.
fn modified_millis(seconds: i64, nanos: i64) -> i64 {
    let fractional = seconds as f64 * 1_000.0 + nanos as f64 / 1_000_000.0;
    let lower = fractional.floor();
    // use the same floating representation as the installed Node Stats
    lower as i64 + i64::from(fractional - lower >= 0.5)
}

/// Inspect metadata without opening devices, pipes or symlink targets.
fn inspect(path: &Path, directory: bool) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(
            libc::O_PATH | libc::O_NOFOLLOW | if directory { libc::O_DIRECTORY } else { 0 },
        )
        .open(path)
}

/// Resolve only through the kernel path of a directory or file we already hold.
fn held_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

impl Assets {
    /// Walk from the held root; open and stat the same regular file identity.
    fn stat(&self, relative: &str) -> io::Result<AssetStat<File>> {
        let mut parent = None;
        let mut parts = Path::new(relative).components().peekable();
        // keep only the current directory descriptor as we walk
        while let Some(Component::Normal(part)) = parts.next() {
            let directory = parts.peek().is_some();
            let under = held_path(parent.as_ref().unwrap_or(&self.0)).join(part);
            let handle = match inspect(&under, directory) {
                Ok(handle) => handle,
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(libc::ENOENT | libc::ENOTDIR | libc::ENAMETOOLONG)
                    ) =>
                {
                    return Ok(AssetStat::Missing);
                }
                Err(error) => return Err(error),
            };
            // the next component stays relative to this held directory
            if directory {
                parent = Some(handle);
                continue;
            }
            let metadata = handle.metadata()?;
            if metadata.is_dir() {
                return Ok(AssetStat::Directory);
            }
            // never reopen special files or traverse a final symlink
            if !metadata.is_file() {
                return Ok(AssetStat::Missing);
            }
            return Ok(AssetStat::File {
                byte_count: metadata.len(),
                modified_ms: modified_millis(metadata.mtime(), metadata.mtime_nsec()),
                source: File::open(held_path(&handle))?,
            });
        }
        // the normalized empty path names the root itself
        Ok(if relative.is_empty() {
            AssetStat::Directory
        } else {
            AssetStat::Missing
        })
    }
}

impl PublishedAssetStore for &Assets {
    type File = File;
    type Error = io::Error;

    /// Connect the physical release lookup to the typed static owner.
    fn stat_published(&mut self, relative: &str) -> io::Result<AssetStat<File>> {
        self.stat(relative)
    }
}

/// Yield only the selected window, under socket backpressure.
fn file_body(mut source: File, window: FileRead) -> io::Result<DeliveryBody> {
    if window.count == 0 {
        return Ok(buffered_body(Bytes::new()));
    }
    source.seek(SeekFrom::Start(window.offset))?;
    let chunks = futures_util::stream::try_unfold(
        (tokio::fs::File::from_std(source), window.count),
        |(mut file, remaining)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let mut bytes = vec![0; remaining.min(CHUNK_BYTES as u64) as usize];
            let read = file.read(&mut bytes).await?;
            // abort the connection rather than silently sending an incomplete representation
            if read == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            bytes.truncate(read);
            Ok(Some((
                Frame::data(Bytes::from(bytes)),
                (file, remaining - read as u64),
            )))
        },
    );
    Ok(StreamBody::new(chunks).boxed_unsync())
}

impl StaticAssetSink<File> for Output {
    /// Stage the open file body without reading it or reopening its name.
    fn end_file(&mut self, source: File, window: FileRead) -> Result<(), InvalidOutput> {
        if self.end.is_some() {
            return Err(InvalidOutput);
        }
        self.end = Some(file_body(source, window).map_err(|_| InvalidOutput)?);
        Ok(())
    }
}
