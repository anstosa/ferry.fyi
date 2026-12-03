//! Parse the passive web deployment contract and admit only the task's proxy hop.

use super::browser_documents::EditorialRelease;
use ferry_application::{
    http::{
        early_policy::PeerTransport,
        http_date::{HeaderDate, parse_header_date},
    },
    ssr::snapshot_scalars::ecmascript_iso,
};
use hyper::HeaderMap;
use std::{
    env, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
};

pub(super) const BASE_ORIGIN: &str = "https://ferry.fyi";
pub(super) const BASE_AUTHORITY: &str = "ferry.fyi";
const MAX_FORWARDED_HOPS: usize = 32;

pub(super) struct DeploymentProfile {
    pub address: SocketAddr,
    pub database_ca: PathBuf,
    pub release_root: PathBuf,
    pub renderer_node: PathBuf,
    pub editorial: EditorialRelease,
}

impl DeploymentProfile {
    /// Bind the explicit production command to the existing passive sidecar topology.
    pub(super) fn load() -> io::Result<Self> {
        // never let the deployment command consume any of the synthetic runtime overrides
        if env::vars_os().any(|(name, _)| name.as_encoded_bytes().starts_with(b"FERRY_LOCAL_")) {
            return Err(io::Error::other(
                "production cannot use local fixture options",
            ));
        }
        let setting = |name| env::var(name).ok();
        let address = passive_address(
            setting("NODE_ENV").as_deref(),
            setting("PROCESS_ROLE").as_deref(),
            setting("RUN_SCHEDULER").as_deref(),
            setting("BASE_URL").as_deref(),
            setting("PORT").as_deref(),
        )?;
        Ok(Self {
            address,
            database_ca: absolute_path("FERRY_RDS_CA_BUNDLE")?,
            release_root: absolute_path("FERRY_RELEASE_ROOT")?,
            renderer_node: absolute_path("FERRY_RENDERER_NODE")?,
            editorial: editorial_release(
                optional_string("RELEASE_VERSION")?,
                optional_string("RELEASE_CREATED_AT")?,
            )?,
        })
    }
}

/// Preserve missing release fields without treating invalid environment bytes as absent.
fn optional_string(name: &'static str) -> io::Result<Option<String>> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(io::Error::other("invalid release metadata")),
    }
}

/// Validate the installed editorial snapshot contract before starting the renderer.
fn editorial_release(
    version: Option<String>,
    published_at: Option<String>,
) -> io::Result<EditorialRelease> {
    let version = version.unwrap_or_else(|| "development".to_owned());
    // bound the public version without exposing unexpected environment values
    if version.len() > 256 || version.chars().any(char::is_control) {
        return Err(io::Error::other("invalid release version"));
    }
    // a valid published instant must already use the same ECMAScript wire spelling
    if let Some(value) = published_at.as_deref()
        && !matches!(parse_header_date(Some(value)), HeaderDate::UtcMillis(time)
            if ecmascript_iso(time).as_deref() == Some(value))
    {
        return Err(io::Error::other("invalid release publication timestamp"));
    }
    Ok(EditorialRelease {
        version,
        published_at,
    })
}

/// Refuse unexpected process modes rather than silently starting a partial scheduler.
fn passive_address(
    environment: Option<&str>,
    role: Option<&str>,
    scheduler: Option<&str>,
    origin: Option<&str>,
    port: Option<&str>,
) -> io::Result<SocketAddr> {
    // production readiness is independent of ownership and never activates effects
    if environment != Some("production")
        || role != Some("web")
        || scheduler != Some("false")
        || !matches!(origin, Some(BASE_ORIGIN | "https://ferry.fyi/"))
    {
        return Err(io::Error::other(
            "production requires the canonical web origin and explicit passive scheduling",
        ));
    }
    let port = port
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or_else(|| io::Error::other("invalid production PORT"))?;
    Ok(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port))
}

/// Read only explicitly configured immutable file or release paths.
fn absolute_path(name: &'static str) -> io::Result<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other(format!("{name} must be an absolute path")))
}

/// Accept forwarded protocol only from the explicit production loopback sidecar.
pub(super) fn transport(
    deployed: bool,
    peer: SocketAddr,
    tls: bool,
    headers: &HeaderMap,
) -> PeerTransport<'_> {
    // a fixture or direct caller cannot upgrade its transport by setting headers
    if !deployed || !peer.ip().to_canonical().is_loopback() {
        return PeerTransport::Direct { tls };
    }
    let mut values = headers.get_all("x-forwarded-proto").iter();
    let forwarded_proto = match (
        values.next().and_then(|value| value.to_str().ok()),
        values.next(),
    ) {
        // only a single unambiguous sidecar assertion may alter the ingress protocol
        (Some(value @ ("http" | "https")), None) => Some(value),
        _ => None,
    };
    PeerTransport::TrustedProxy {
        tls,
        forwarded_proto,
    }
}

/// Resolve trusted loopback hops from right to left without accepting spoofable left edges.
pub(super) fn client_ip(deployed: bool, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    let ip = peer.ip().to_canonical();
    // direct traffic is partitioned by the socket peer, not a claimed source address
    if !deployed || !ip.is_loopback() {
        return ip;
    }
    let forwarded = headers.get_all("x-forwarded-for");
    let mut values = Vec::new();
    // bound combined headers before walking the chain in reverse
    for header in &forwarded {
        let Ok(value) = header.to_str() else {
            return ip;
        };
        // keep all physical list fields in their original order
        for address in value.split(',') {
            if values.len() == MAX_FORWARDED_HOPS {
                return ip;
            }
            values.push(address.trim());
        }
    }
    let mut farthest = ip;
    // trust only loopback hops; the first other peer stops the walk
    for address in values.into_iter().rev() {
        let Ok(address) = address.parse::<IpAddr>() else {
            return ip;
        };
        farthest = address.to_canonical();
        if !farthest.is_loopback() {
            break;
        }
    }
    farthest
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Require an explicit passive ECS process on numeric loopback.
    #[test]
    fn accepts_only_passive_web_on_task_loopback() {
        let address = |scheduler, origin, port| {
            passive_address(Some("production"), Some("web"), scheduler, origin, port)
        };
        assert_eq!(
            address(Some("false"), Some(BASE_ORIGIN), Some("4040")).unwrap(),
            "127.0.0.1:4040".parse().unwrap()
        );
        assert!(address(Some("true"), Some(BASE_ORIGIN), Some("4040")).is_err());
        assert!(address(None, Some(BASE_ORIGIN), Some("4040")).is_err());
        assert!(
            address(
                Some("false"),
                Some("https://ferry.fyi.invalid"),
                Some("4040")
            )
            .is_err()
        );
        assert!(address(Some("false"), Some(BASE_ORIGIN), Some("0")).is_err());
    }

    /// Match the legacy version default and require canonical timestamps.
    #[test]
    fn preserves_public_release_metadata() {
        let default = editorial_release(None, None).unwrap();
        assert_eq!(default.version, "development");
        assert_eq!(default.published_at, None);
        let mut build = editorial_release(
            Some("1.2.3".to_owned()),
            Some("2026-08-01T12:00:00.000Z".to_owned()),
        )
        .unwrap();
        assert_eq!(build.version, "1.2.3");
        assert_eq!(
            build.published_at.take().as_deref(),
            Some("2026-08-01T12:00:00.000Z")
        );
        assert!(editorial_release(None, Some("2026-08-01".to_owned())).is_err());
        assert!(editorial_release(Some("bad\nversion".to_owned()), None).is_err());
    }

    /// Verify forwarding trust, address partitioning, and repeated-protocol refusal.
    #[test]
    fn derives_only_loopback_proxy_assertions() {
        let local = "127.0.0.1:9".parse().unwrap();
        let direct: SocketAddr = "192.0.2.4:9".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.append(
            "x-forwarded-for",
            "192.0.2.40, 198.51.100.7".parse().unwrap(),
        );
        headers.append("x-forwarded-for", "127.0.0.1".parse().unwrap());
        headers.append("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(
            transport(true, local, false, &headers).effective_protocol(),
            "https"
        );
        assert_eq!(
            transport(false, local, false, &headers).effective_protocol(),
            "http"
        );
        assert_eq!(
            transport(true, direct, false, &headers).effective_protocol(),
            "http"
        );
        assert_eq!(
            client_ip(true, local, &headers),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        assert_eq!(client_ip(true, direct, &headers), direct.ip());
        headers.append("x-forwarded-proto", "http".parse().unwrap());
        assert_eq!(
            transport(true, local, false, &headers).effective_protocol(),
            "http"
        );
    }
}
