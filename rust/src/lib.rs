//! Dependency-free workspace root for the provisional foundation catalog.
//! HTTP, database, and scheduler implementations are not part of this crate yet.
//! Optional features check a complete selection shape; none activates a dependency.

#![no_std]
#![forbid(unsafe_code)]

// check explicit selections without activating the bare workspace
#[cfg(any(
    feature = "foundation-selection",
    feature = "tls-aws-lc",
    feature = "tls-ring",
    feature = "tls-openssl",
    feature = "pg-tokio-postgres-rustls",
    feature = "pg-rustls-tokio-postgres",
    feature = "s3-reqwest-sigv4",
    feature = "s3-sdk",
    feature = "compression-unified-path",
    feature = "compression-tokio",
    feature = "compression-gzip",
    feature = "compression-brotli",
    feature = "compression-zlib",
    feature = "compression-second-path",
    feature = "compression-raw-deflate",
    feature = "compression-blanket-codecs"
))]
mod feature_policy;
