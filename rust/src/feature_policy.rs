//! Compile-time compatibility checks, not approval of a dependency graph.

// require the sole reviewed provider posture
#[cfg(any(
    not(feature = "tls-aws-lc"),
    feature = "tls-ring",
    feature = "tls-openssl"
))]
compile_error!("foundation: select aws-lc and no second TLS provider");

// require exactly one PostgreSQL TLS connector
#[cfg(any(
    all(
        feature = "pg-tokio-postgres-rustls",
        feature = "pg-rustls-tokio-postgres"
    ),
    not(any(
        feature = "pg-tokio-postgres-rustls",
        feature = "pg-rustls-tokio-postgres"
    ))
))]
compile_error!("foundation: select exactly one PostgreSQL TLS connector");

// require exactly one private object client
#[cfg(any(
    all(feature = "s3-reqwest-sigv4", feature = "s3-sdk"),
    not(any(feature = "s3-reqwest-sigv4", feature = "s3-sdk"))
))]
compile_error!("foundation: select exactly one private S3 implementation");

// keep one shared response compression path
#[cfg(not(feature = "compression-unified-path"))]
compile_error!("foundation: unified compression path required");

// preserve the observed encodings and async transport
#[cfg(not(all(
    feature = "compression-tokio",
    feature = "compression-gzip",
    feature = "compression-brotli",
    feature = "compression-zlib"
)))]
compile_error!("foundation: compression requires Tokio, gzip, Brotli and zlib");

// reject a second compression layer
#[cfg(feature = "compression-second-path")]
compile_error!("foundation: second compression path forbidden");

// require the zlib framing used by the HTTP deflate coding
#[cfg(feature = "compression-raw-deflate")]
compile_error!("foundation: raw deflate forbidden");

// keep unrelated codec families off the graph
#[cfg(feature = "compression-blanket-codecs")]
compile_error!("foundation: blanket codec selection forbidden");
