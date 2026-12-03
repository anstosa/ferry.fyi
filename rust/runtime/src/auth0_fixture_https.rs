//! Verify one synthetic Auth0-style token through bounded local discovery and JWKS HTTPS.

use super::{
    fixture_https::{Authority, FixtureHttpsError, HttpsClient},
    jwt_claims::{
        ClaimValidationError, ClaimsClock, InstalledClaimPolicy, validate_verified_claims,
    },
    jwt_signature::{
        JwsVerificationError, TrustedRs256Key, untrusted_rs256_key_id, verify_compact_rs256,
    },
    production_http::{Auth0Verifier, ProductionAuthError},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ferry_application::http::oauth_verification::{ConfirmationClaim, VerifiedAccessToken};
use hyper::{StatusCode, Uri};
use rustls::RootCertStore;
use serde::Deserialize;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

const HOST: &str = "fixture-auth0.invalid";
const ISSUER: &str = "https://fixture-auth0.invalid/";
const AUDIENCE: &str = "https://ferry.fyi/api";
const DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
const JWKS_URL: &str = "https://fixture-auth0.invalid/.well-known/jwks.json";
const JWKS_PATH: &str = "/.well-known/jwks.json";
const MAX_DISCOVERY_BODY: usize = 32 * 1024;
const MAX_JWKS_BODY: usize = 256 * 1024;
const MAX_JWKS_KEYS: usize = 32;
const MAX_JWK_COMPONENT_ENCODED_BYTES: usize = 1_368;
const FIXTURE_NOW_MS: i64 = 1_800_000_000_000;
const REQUEST_BUDGET: Duration = Duration::from_millis(1_500);
const UNKNOWN_KID_HEADER: &str =
    "eyJhbGciOiJSUzI1NiIsImtpZCI6ImZpeHR1cmUtdW5rbm93biIsInR5cCI6IkpXVCJ9";

// this token was signed by a disposable local OpenSSL key and is not an application credential
const TOKEN: &str = concat!(
    "eyJhbGciOiJSUzI1NiIsImtpZCI6ImZpeHR1cmUtMjAyNiIsInR5cCI6IkpXVCJ9.",
    "eyJpc3MiOiJodHRwczovL2ZpeHR1cmUtYXV0aDAuaW52YWxpZC8iLCJhdWQiOiJodHRw",
    "czovL2ZlcnJ5LmZ5aS9hcGkiLCJleHAiOjIwMDAwMDAwMDAsIm5iZiI6MTcwMDAwMDAw",
    "MCwiaWF0IjoxODAwMDAwMDAwLCJzdWIiOiJmaXh0dXJlLXVzZXIiLCJjbGllbnRfaWQi",
    "OiJmaXh0dXJlLWNsaWVudCIsImp0aSI6ImZpeHR1cmUtdG9rZW4iLCJjbmYiOnsiamt0",
    "IjoiZml4dHVyZS10aHVtYnByaW50In19.",
    "KCGB3ImGscSl9-qovkAg5LDiBkLW7KhJ3O2hMTCnYdKcxsfot9ilshOwz5BcGmJTidHK",
    "CfnbMZ7F-p8aArl8plI128eSooL6u3ON_PlUK-8l3jouJ3gzD1BTe4kaSWHgPhKP-u8Z",
    "MvFyVPPGzsOCCm8D9tSjy6ffYerquJiwrekaP-tMRfcL9mYnRcR6lCeWGLtPgLuGJxLg",
    "bdzolY80Ngbn8ikZVaBPkA8ZcT75uJ_rIzghTeOG0r7LMIn_RtfS8xXkfeXhEfc1Ja",
    "ylOfexzv0L31l4_x72Vqf4nWCbypSwhAjadkszCHKq13EZ8-oFoDKkNhVFliR-wLngm",
    "Km9Zg",
);

/// Retain only stable phases and status codes in fixture diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Auth0FixtureError {
    Transport(FixtureHttpsError),
    HttpStatus(u16),
    Discovery,
    Jwks,
    Key,
    Signature(JwsVerificationError),
    Claims(ClaimValidationError),
    Production(ProductionAuthError),
    Verification,
}

#[derive(Deserialize)]
struct DiscoveryDocument {
    issuer: String,
    jwks_uri: String,
}

#[derive(Deserialize)]
struct JwkSet {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    alg: Option<String>,
    e: Option<String>,
    kid: Option<String>,
    kty: String,
    n: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
}

struct SelectedKey {
    exponent: Vec<u8>,
    key_id: String,
    modulus: Vec<u8>,
}

struct FixtureClock;

impl ClaimsClock for FixtureClock {
    /// Return the caller-owned deterministic wall clock for this synthetic claim set.
    fn now_ms(&mut self) -> i64 {
        FIXTURE_NOW_MS
    }
}

/// Exercise discovery, exact-origin JWKS selection, RS256, and claim projection over local TLS.
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), Auth0FixtureError> {
    let production = Auth0Verifier::local_fixture(HOST, AUDIENCE, endpoint, roots.clone())
        .map_err(Auth0FixtureError::Production)?;
    let client = HttpsClient::new(endpoint, roots, Authority::Auth0Fixture)
        .map_err(Auth0FixtureError::Transport)?;
    let production_token = production
        .verify_access_token(TOKEN, FIXTURE_NOW_MS)
        .await
        .map_err(Auth0FixtureError::Production)?;
    // require the production adapter to project the same verified identity
    if production_token.subject.as_deref() != Some("fixture-user")
        || production_token.issued_at_seconds != Some(1_800_000_000.0)
        || !matches!(
            production_token.confirmation,
            ConfirmationClaim::Thumbprint(ref value) if value == "fixture-thumbprint"
        )
    {
        return Err(Auth0FixtureError::Verification);
    }
    let (_, token_suffix) = TOKEN
        .split_once('.')
        .ok_or(Auth0FixtureError::Verification)?;
    let unknown_token = format!("{UNKNOWN_KID_HEADER}.{token_suffix}");
    let first_unknown = production
        .verify_access_token(&unknown_token, FIXTURE_NOW_MS)
        .await;
    let repeated_unknown = production
        .verify_access_token(&unknown_token, FIXTURE_NOW_MS)
        .await;
    // both attempts fail while the repeated arbitrary kid opens no second refresh
    if first_unknown.is_ok() || repeated_unknown.is_ok() {
        return Err(Auth0FixtureError::Verification);
    }
    let token = verify_access_token(&client, TOKEN).await?;
    // require the original fixture adapter to preserve the same application projection
    if token.subject.as_deref() != Some("fixture-user")
        || token.issued_at_seconds != Some(1_800_000_000.0)
        || !matches!(
            token.confirmation,
            ConfirmationClaim::Thumbprint(ref value) if value == "fixture-thumbprint"
        )
    {
        return Err(Auth0FixtureError::Verification);
    }
    Ok(())
}

/// Verify an exact fixture JWT through pinned discovery, JWK selection and installed claim policy.
pub(super) async fn verify_access_token(
    client: &HttpsClient,
    compact: &str,
) -> Result<VerifiedAccessToken, Auth0FixtureError> {
    let deadline = Instant::now() + REQUEST_BUDGET;
    let discovery_target = DISCOVERY_PATH
        .parse::<Uri>()
        .map_err(|_| Auth0FixtureError::Discovery)?;
    let discovery_bytes =
        fetch_json(client, discovery_target, MAX_DISCOVERY_BODY, deadline).await?;
    let discovery: DiscoveryDocument =
        serde_json::from_slice(&discovery_bytes).map_err(|_| Auth0FixtureError::Discovery)?;
    // bind both metadata identity and the key endpoint before a second request can start
    if discovery.issuer != ISSUER {
        return Err(Auth0FixtureError::Discovery);
    }
    let jwks_target = canonical_jwks_target(&discovery.jwks_uri)?;
    let key_id = untrusted_rs256_key_id(compact).map_err(Auth0FixtureError::Signature)?;
    let jwks_bytes = fetch_json(client, jwks_target, MAX_JWKS_BODY, deadline).await?;
    let key = select_key(&jwks_bytes, &key_id)?;
    let trusted = TrustedRs256Key::from_components(&key.key_id, &key.modulus, &key.exponent)
        .ok_or(Auth0FixtureError::Key)?;
    let payload = verify_compact_rs256(compact, trusted).map_err(Auth0FixtureError::Signature)?;
    let policy = InstalledClaimPolicy::new(ISSUER, AUDIENCE)
        .ok_or(Auth0FixtureError::Claims(ClaimValidationError::Issuer))?;
    validate_verified_claims(&payload, &policy, &mut FixtureClock)
        .map_err(Auth0FixtureError::Claims)
}

/// Read one JSON response under the original discovery-and-key absolute deadline.
async fn fetch_json(
    client: &HttpsClient,
    target: Uri,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, Auth0FixtureError> {
    let response = client
        .get(target, "application/json", deadline)
        .await
        .map_err(Auth0FixtureError::Transport)?;
    // never parse an error representation as metadata or key material
    if response.status() != StatusCode::OK {
        return Err(Auth0FixtureError::HttpStatus(response.status().as_u16()));
    }
    response
        .body(limit, deadline)
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(Auth0FixtureError::Transport)
}

/// Reduce only the exact canonical in-origin JWKS URL to an origin-form target.
fn canonical_jwks_target(value: &str) -> Result<Uri, Auth0FixtureError> {
    let absolute = value
        .parse::<Uri>()
        .map_err(|_| Auth0FixtureError::Discovery)?;
    // forbid alternate scheme, authority, port, path, and query before network I/O
    if value != JWKS_URL
        || absolute.scheme_str() != Some("https")
        || absolute.authority().map(|value| value.as_str()) != Some(HOST)
        || absolute.path_and_query().map(|value| value.as_str()) != Some(JWKS_PATH)
    {
        return Err(Auth0FixtureError::Discovery);
    }
    JWKS_PATH
        .parse::<Uri>()
        .map_err(|_| Auth0FixtureError::Discovery)
}

/// Select one exact signing JWK while tolerating unrelated rotation entries.
fn select_key(bytes: &[u8], key_id: &str) -> Result<SelectedKey, Auth0FixtureError> {
    let set: JwkSet = serde_json::from_slice(bytes).map_err(|_| Auth0FixtureError::Jwks)?;
    // bound both iteration and selection ambiguity
    if set.keys.len() > MAX_JWKS_KEYS {
        return Err(Auth0FixtureError::Jwks);
    }
    let mut selected = set
        .keys
        .into_iter()
        .filter(|key| key.kid.as_deref() == Some(key_id));
    let key = selected.next().ok_or(Auth0FixtureError::Key)?;
    // duplicate identifiers prevent a deterministic trusted-key selection
    if selected.next().is_some() {
        return Err(Auth0FixtureError::Key);
    }
    // this fixture supports only an explicit RSA signing key for the protected RS256 algorithm
    if key.kty != "RSA"
        || key.alg.as_deref() != Some("RS256")
        || key.usage.as_deref() != Some("sig")
    {
        return Err(Auth0FixtureError::Key);
    }
    let modulus = decode_component(key.n.as_deref().ok_or(Auth0FixtureError::Key)?)?;
    let exponent = decode_component(key.e.as_deref().ok_or(Auth0FixtureError::Key)?)?;
    Ok(SelectedKey {
        exponent,
        key_id: key.kid.ok_or(Auth0FixtureError::Key)?,
        modulus,
    })
}

/// Decode one canonical base64url UInt within the RSA component allocation budget.
fn decode_component(value: &str) -> Result<Vec<u8>, Auth0FixtureError> {
    // reject empty and oversized encodings before allocating decoded bytes
    if value.is_empty() || value.len() > MAX_JWK_COMPONENT_ENCODED_BYTES {
        return Err(Auth0FixtureError::Key);
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| Auth0FixtureError::Key)?;
    // JWK UInt values use a minimal unsigned representation and canonical no-pad encoding
    if decoded.first() == Some(&0) || URL_SAFE_NO_PAD.encode(&decoded) != value {
        return Err(Auth0FixtureError::Key);
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reject alternate key origins, ports, paths, and queries before transport selection.
    #[test]
    fn rejects_alien_jwks_urls() {
        assert_eq!(
            canonical_jwks_target(JWKS_URL)
                .expect("canonical fixture URI")
                .to_string(),
            JWKS_PATH
        );
        // every alternate URL must fail without yielding an origin-form request target
        for alien in [
            "http://fixture-auth0.invalid/.well-known/jwks.json",
            "https://alien.invalid/.well-known/jwks.json",
            "https://fixture-auth0.invalid:443/.well-known/jwks.json",
            "https://fixture-auth0.invalid/jwks.json",
            "https://fixture-auth0.invalid/.well-known/jwks.json?next=alien",
        ] {
            assert_eq!(
                canonical_jwks_target(alien).err(),
                Some(Auth0FixtureError::Discovery)
            );
        }
    }

    /// Select one exact RSA rotation entry and reject unknown or duplicate key identifiers.
    #[test]
    fn selects_one_bounded_rotation_key() {
        let rotating = br#"{"keys":[{"kty":"EC","kid":"old"},{"kty":"RSA","kid":"current","use":"sig","alg":"RS256","n":"AQ","e":"Aw"}]}"#;
        let key = select_key(rotating, "current").expect("current rotation key");
        assert_eq!(key.key_id, "current");
        assert_eq!(key.modulus, [1]);
        assert_eq!(key.exponent, [3]);
        assert_eq!(
            select_key(rotating, "unknown").err(),
            Some(Auth0FixtureError::Key)
        );
        let duplicate =
            br#"{"keys":[{"kty":"RSA","kid":"current"},{"kty":"RSA","kid":"current"}]}"#;
        assert_eq!(
            select_key(duplicate, "current").err(),
            Some(Auth0FixtureError::Key)
        );
    }
}
