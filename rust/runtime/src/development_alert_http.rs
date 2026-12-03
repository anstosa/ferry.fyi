//! Own the development-only bulletin cache on one isolated non-Send actor thread.

use super::{Output, wsf_seed_catalog::SeedCatalog};
use ferry_application::{
    api::{
        development_alert_route::{DevelopmentAlertExecution, execute_development_alert_input},
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_development_alert_application::{
            OrdinaryDevelopmentAlert, execute_prepared_ordinary_development_alert,
        },
    },
    contract::WsfStatus,
    http::{freshness::Freshness, ordinary_request_body::BoundOrdinaryApplicationRequest},
    jobs::{
        wsf_bulletin_cache::{
            WsfBulletinCache, WsfBulletinInput, WsfBulletinNormalizationAuthority,
            WsfSerializedBulletin,
        },
        wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    },
    ssr::{document_cache::HostProfile, route_match::get_public_ssr_host_profile},
};
use hyper::Uri;
use serde::Deserialize;
use serde_json::Value;
use std::{
    io,
    sync::{Mutex, mpsc},
    thread::{self, JoinHandle},
};
use tokio::sync::oneshot;

enum Command {
    Execute {
        input: WsfBulletinInput,
        response: oneshot::Sender<Result<WsfSerializedBulletin, ()>>,
    },
    Stop,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BulletinDocument {
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(default)]
    body_text: Option<String>,
    date: f64,
    terminal_id: String,
    title: String,
    #[serde(default)]
    url: Option<String>,
}

struct ParsedUrl {
    authority: String,
    hash: String,
    hostname: String,
    pathname: String,
    scheme: String,
    search: String,
}

struct DevelopmentAuthority {
    catalog: SeedCatalog,
}

impl DevelopmentAuthority {
    /// Enable dynamic HTML only inside the explicitly mounted development actor.
    fn bundled() -> io::Result<Self> {
        let mut catalog = SeedCatalog::bundled()
            .map_err(|_| io::Error::other("invalid development alert catalog"))?;
        catalog.enable_live_provider();
        Ok(Self { catalog })
    }
}

impl WsfBulletinNormalizationAuthority for DevelopmentAuthority {
    type HtmlError = super::wsf_seed_catalog::SeedCatalogError;
    type ParsedUrl = ParsedUrl;

    /// Reuse the pinned native HTML formatter enabled only for this local actor.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        self.catalog.html_to_text(html)
    }

    /// Reuse the generated terminal-alias authority retained by the seed catalog.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        self.catalog.terminal_abbreviation(alias)
    }

    /// Resolve only canonical checked-in terminal slugs.
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        WsfTerminalStaticAuthority
            .public_terminal_slug(terminal_id)
            .map(str::to_owned)
    }

    /// Parse the HTTP(S) and root-relative subset that can match a Ferry FYI alert landing.
    fn parse_whatwg_url(&mut self, url: &str, base: &str) -> Option<Self::ParsedUrl> {
        parse_alert_url(url, base)
    }

    /// Return the parsed hostname independently of its optional port.
    fn whatwg_hostname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hostname.clone()
    }

    /// Return the normalized absolute pathname.
    fn whatwg_pathname(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.pathname.clone()
    }

    /// Preserve the optional leading question mark.
    fn whatwg_search(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.search.clone()
    }

    /// Preserve the optional leading fragment mark.
    fn whatwg_hash(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.hash.clone()
    }

    /// Replace only the pathname after the typed owner validates its exact numeric landing.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        parsed.pathname = pathname.to_owned();
    }

    /// Serialize the complete absolute URL after a pathname repair.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        format!(
            "{}://{}{}{}{}",
            parsed.scheme, parsed.authority, parsed.pathname, parsed.search, parsed.hash
        )
    }

    /// Reuse the canonical SSR host-profile decision rather than an ad hoc hostname list.
    fn is_ferry_fyi_public_host(&mut self, hostname: &str) -> bool {
        matches!(
            get_public_ssr_host_profile(Some(hostname)),
            Some(HostProfile::FerryFyi)
        )
    }
}

/// Parse only URL shapes whose normalized pathname can equal the numeric alert landing.
fn parse_alert_url(url: &str, base: &str) -> Option<ParsedUrl> {
    // reject a changed base or input outside the local request budget
    if base != "https://ferry.fyi" || url.is_empty() || url.len() > 8 * 1024 {
        return None;
    }
    let (without_hash, hash) = url
        .split_once('#')
        .map_or((url, String::new()), |(value, hash)| {
            (value, format!("#{hash}"))
        });
    // resolve only shapes that can inherit or explicitly name an HTTP(S) authority
    let absolute = if without_hash.starts_with("//") {
        format!("https:{without_hash}")
    } else if without_hash.starts_with('/') {
        format!("https://ferry.fyi{without_hash}")
    } else if without_hash.starts_with("http://") || without_hash.starts_with("https://") {
        without_hash.to_owned()
    } else if !without_hash.split('/').next()?.contains(':') {
        format!("https://ferry.fyi/{without_hash}")
    } else {
        return None;
    };
    let uri: Uri = absolute.parse().ok()?;
    let authority = uri.authority()?;
    let scheme = uri.scheme_str()?;
    // only HTTP(S) inputs can participate in the public host-profile repair
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    Some(ParsedUrl {
        authority: authority.as_str().to_owned(),
        hash,
        hostname: authority.host().to_owned(),
        pathname: uri.path().to_owned(),
        scheme: scheme.to_owned(),
        search: uri
            .query()
            .map_or(String::new(), |query| format!("?{query}")),
    })
}

impl From<BulletinDocument> for WsfBulletinInput {
    /// Transfer one validated JSON document into the typed bulletin model input.
    fn from(document: BulletinDocument) -> Self {
        Self {
            body_html: document.body_html,
            body_text: document.body_text,
            date: document.date,
            terminal_id: document.terminal_id,
            title: document.title,
            url: document.url,
        }
    }
}

pub(super) struct DevelopmentAlertHttp {
    sender: mpsc::Sender<Command>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DevelopmentAlertHttp {
    /// Start one isolated cache owner without enabling notification, SQL, or network effects.
    pub(super) fn fixture() -> io::Result<Self> {
        let authority = DevelopmentAuthority::bundled()?;
        let (sender, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ferry-development-alert".into())
            .spawn(move || actor(receiver, authority))?;
        Ok(Self {
            sender,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Execute one exact development POST and deliver its typed ordinary response.
    pub(super) async fn write(
        &self,
        request: BoundOrdinaryApplicationRequest<'_, Value>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        status: impl FnOnce() -> WsfStatus,
        output: &mut Output,
    ) -> Result<bool, ()> {
        let document = request.body().cloned().unwrap_or(Value::Null);
        let input = serde_json::from_value::<BulletinDocument>(document)
            .map(WsfBulletinInput::from)
            .map_err(|_| ())?;
        let (response, receipt) = oneshot::channel();
        self.sender
            .send(Command::Execute { input, response })
            .map_err(|_| ())?;
        let serialized = receipt.await.map_err(|_| ())??;
        // only the typed canonical route may own and write the prepared model
        match execute_prepared_ordinary_development_alert(request, environment, serialized, status)
            .map_err(|_| ())?
        {
            OrdinaryDevelopmentAlert::Response(response) => {
                response.write(freshness, output).map_err(|_| ())?;
                Ok(true)
            }
            OrdinaryDevelopmentAlert::Other(_) => Ok(false),
        }
    }

    /// Drain the actor queue and join its exact thread without blocking an async worker.
    pub(super) async fn close(&self) {
        let _ = self.sender.send(Command::Stop);
        let thread = self.thread.lock().expect("development alert thread").take();
        // a repeated close has no remaining actor custody
        if let Some(thread) = thread {
            let _ = tokio::task::spawn_blocking(move || thread.join()).await;
        }
    }
}

/// Run the process-global create-only cache and discard every disabled notification handoff.
fn actor(receiver: mpsc::Receiver<Command>, mut authority: DevelopmentAuthority) {
    let mut cache = WsfBulletinCache::default();
    // keep the non-Send cache and every constructor notification on this one thread
    while let Ok(command) = receiver.recv() {
        match command {
            Command::Execute { input, response } => {
                let result = execute_development_alert_input(&input, &mut cache, &mut authority)
                    .map(
                        |DevelopmentAlertExecution {
                             serialized,
                             creation_notification,
                         }| {
                            // local debug responses intentionally disable all notification effects
                            drop(creation_notification);
                            serialized
                        },
                    )
                    .map_err(|_| ());
                let _ = response.send(result);
            }
            Command::Stop => return,
        }
    }
}
