//! Finish the five proven simple OPTIONS child routers after their application auth.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response_writer::BufferedResponseSink,
        framed_request_body::DrainedBodyOutput,
        router_options::{RouterOptionsPrivacy, write_router_options},
    },
};

use super::{
    operation_match::request_path,
    ordinary_api_dispatch::{OrdinaryChildOptionsMatch, match_ordinary_child_options},
    ordinary_ingress_policy_wire::finalize_ordinary_options_child_fallback,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_options_auth::{BoundOrdinaryOptionsChild, OrdinaryOptionsAuthMount},
};

/// Borrow the exact case-insensitive mount's original local path without its query.
pub(super) fn ordinary_options_local_path<'target>(
    target: &'target str,
    mount: &str,
) -> Option<&'target str> {
    let path = request_path(target)?;
    let prefix = path.get(..mount.len())?;
    // lookalike prefixes and inconsistent mounts do not own the request
    if !prefix.eq_ignore_ascii_case(mount) {
        return None;
    }
    match path.get(mount.len()..)? {
        "" => Some("/"),
        suffix if suffix.starts_with('/') => Some(suffix),
        _ => None,
    }
}

/// Write an automatic response or API fallback without dispatching a registered method.
///
/// An unresolved child retains its next middleware, including the independent
/// admin owner and leaderboard subject gates.
pub fn settle_ordinary_options_child<'request, T, O: BufferedResponseSink>(
    selected: BoundOrdinaryOptionsChild<'request, T>,
    _drained: DrainedBodyOutput,
    wsf_status: impl FnOnce() -> WsfStatus,
    output: &mut O,
) -> Result<Option<BoundOrdinaryOptionsChild<'request, T>>, OrdinaryTerminalError<O::Error>> {
    use OrdinaryChildOptionsMatch as Match;
    use OrdinaryOptionsAuthMount as Mount;
    use RouterOptionsPrivacy as Privacy;
    // the actual child use middleware selects privacy before any method match
    let (mount, privacy) = match selected.mount() {
        Mount::Ads => ("/api/ads", Privacy::NoFollow),
        Mount::Tickets => ("/api/tickets", Privacy::Inherit),
        Mount::User => ("/api/user", Privacy::Inherit),
        Mount::Supporter => ("/api/supporter", Privacy::NoFollow),
        Mount::IosMigration => ("/api/ios-migration", Privacy::NoStore),
        Mount::Admin | Mount::Leaderboards => return Ok(Some(selected)),
    };
    let request = selected.request();
    let ingress = request.ingress();
    // continue only within the exact selected mount
    let Some(local) = ordinary_options_local_path(ingress.request().target, mount) else {
        return Ok(Some(selected));
    };
    match match_ordinary_child_options(mount, local, selected.environment()) {
        Match::Held => return Ok(Some(selected)),
        Match::Matched(methods) => {
            // direct router output uses the earlier minute result without sampling wsf
            write_router_options(
                ingress,
                methods,
                request.rate_headers.as_ref(),
                privacy,
                output,
            )
            .map_err(OrdinaryTerminalError::Output)?;
        }
        fallback @ (Match::Unmatched | Match::InvalidParameter) => {
            // the shared api error overrides the child's cache policy and retains the rate result
            let hsts = ingress.selection().strict_transport_security;
            let (_, admitted, _) = selected.into_parts();
            let response = finalize_ordinary_options_child_fallback(
                admitted,
                matches!(fallback, Match::InvalidParameter),
                wsf_status,
            )
            .map_err(OrdinaryTerminalError::Wire)?;
            response
                .write(hsts, output)
                .map_err(OrdinaryTerminalError::Output)?;
        }
    }
    Ok(None)
}
