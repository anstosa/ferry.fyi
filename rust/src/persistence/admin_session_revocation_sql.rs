//! Existing revocation table reads and advisory lock, using typed driver parameters.

pub const CLEANUP_EXPIRED: &str =
    r#"DELETE FROM "AdminSessionRevocations" WHERE "expiresAt" <= $1;"#;
pub const READ_BY_SUBJECT_HASH: &str = r#"SELECT "expiresAt", "revokedAfter" FROM "AdminSessionRevocations" WHERE "subjectHash" = $1;"#;
pub const READ_BY_SUBJECT_HASH_FOR_UPDATE: &str = r#"SELECT "expiresAt", "revokedAfter"
FROM "AdminSessionRevocations" WHERE "subjectHash" = $1 FOR UPDATE;"#;
pub const ACQUIRE_SUBJECT_AUTHORIZATION_LOCK: &str =
    "SELECT pg_advisory_xact_lock($1::integer, $2::integer);";
/// The adapter binds the same model timestamp for createdAt and updatedAt.
pub const UPSERT_WATERMARK: &str = r#"INSERT INTO "AdminSessionRevocations"
("subjectHash", "revokedAfter", "expiresAt", "createdAt", "updatedAt")
VALUES ($1, $2, $3, $4, $4)
ON CONFLICT ("subjectHash") DO UPDATE SET
    "subjectHash" = EXCLUDED."subjectHash",
    "revokedAfter" = EXCLUDED."revokedAfter",
    "expiresAt" = EXCLUDED."expiresAt",
    "updatedAt" = EXCLUDED."updatedAt";"#;

/// Encode only a native HMAC digest into the existing lowercase string primary key.
pub fn subject_hash_key(digest: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut destination = [0; 64];
    // generate exactly two ascii bytes for each digest byte
    for (byte, pair) in digest.iter().zip(destination.chunks_exact_mut(2)) {
        pair[0] = HEX[(byte >> 4) as usize];
        pair[1] = HEX[(byte & 15) as usize];
    }
    destination
}
