//! Normalize the active NWS collection before qualifying a ferry pair.

use super::nws_geography::{Coverage, Pair};
use ferry_application::{
    api::ordinary_public_nonwsf_application::weather_wire_timestamp,
    http::http_date::{HeaderDate, parse_header_date},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const FRESH_MS: i64 = 120_000;
pub(super) const RETIREMENT_BUDGET: usize = 8_192;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Unavailable {
    Source,
    Incomplete,
    RetirementContinuityLost,
    Coverage,
}

impl Unavailable {
    // publish the stable client reason
    pub(super) fn wire(self) -> &'static str {
        match self {
            Self::Source => "source-unavailable",
            Self::Incomplete | Self::RetirementContinuityLost => "incomplete",
            Self::Coverage => "coverage-unavailable",
        }
    }
}

pub(super) struct Snapshot {
    messages: Vec<Message>,
    origins: BTreeMap<String, Origin>,
    retirements: Retirements,
    pub updated_at: Option<i64>,
}

struct Message {
    id: Option<String>,
    coverage: Coverage,
    properties: Value,
    sent: Option<i64>,
    references: Vec<Reference>,
    kind: MessageType,
    vtec: Option<Vtec>,
    ended_at: Option<i64>,
    invalid: bool,
    withdrawn: bool,
    ambiguous_scope: Vec<Coverage>,
    scheduled_retirements: Vec<Retirement>,
}

struct MessageTimes {
    sent: i64,
    effective: i64,
    expires: i64,
    onset: Option<i64>,
    ends: Option<i64>
}

#[derive(Clone, Copy, PartialEq)]
enum MessageType {
    Alert,
    Update,
    Cancel,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct Reference {
    id: String,
    sent: i64,
}

#[derive(Clone, PartialEq)]
struct Retirement {
    through: Option<i64>,
    at: Option<i64>,
    scope: Option<Coverage>
}

#[derive(Default)]
struct Retirements {
    by_message: BTreeMap<Reference, Vec<Retirement>>,
    cost: usize
}

impl Retirements {
    // keep unbound retirements until a publication proves their lifetime
    fn carry(previous: Option<&Snapshot>, now: i64) -> Self {
        let Some(previous) = previous else {
            return Self::default();
        };
        let mut held = Self::default();
        // keep the original proof through gaps in collection membership
        for (target, retirements) in &previous.retirements.by_message {
            let retained = retirements
                .iter()
                .filter(|effect| effect.through.is_none_or(|through| now <= through))
                .cloned()
                .collect::<Vec<_>>();
            // drop empty identity entries as evidence ages out
            if !retained.is_empty() {
                held.cost += retained.iter().map(Retirement::cost).sum::<usize>();
                held.by_message.insert(target.clone(), retained);
            }
        }
        held
    }

    // retain the proof without silently evicting another active retirement
    fn remember(
        &mut self,
        target: &Message,
        at: Option<i64>,
        scope: Option<Coverage>,
        now: i64
    ) -> Result<(), Unavailable> {
        let Some(key) = target.reference() else {
            return Ok(());
        };
        let Some(through) = target.retirement_through(at) else {
            return Ok(());
        };
        // an already expired lifetime cannot create held state
        if through < now {
            return Ok(());
        }
        self.record(key, Retirement { through: Some(through), at, scope })
    }

    // retain an exact cancellation while its publication lifetime is unknown
    fn remember_pending(&mut self, key: Reference) -> Result<(), Unavailable> {
        self.record(key, Retirement { through: None, at: None, scope: None })
    }

    // share the bounded budget between pending and known publication lifetimes
    fn record(&mut self, key: Reference, effect: Retirement) -> Result<(), Unavailable> {
        if let Some(same) = self.by_message.get_mut(&key).and_then(|held| {
            held.iter_mut().find(|prior| prior.at == effect.at && prior.scope == effect.scope)
        })
        {
            // a repeated cancellation cannot erase a known publication deadline
            if let Some(through) = effect.through {
                same.bind_lifetime(through);
            }
            return Ok(());
        }
        let cost = effect.cost();
        // fail closed on overflow instead of allowing a retired warning to reappear
        if self.cost + cost > RETIREMENT_BUDGET {
            return Err(Unavailable::RetirementContinuityLost);
        }
        self.cost += cost;
        self.by_message.entry(key).or_default().push(effect);
        Ok(())
    }
}

impl Retirement {
    // bind the deadline to the observed publication lifetime
    fn bind_lifetime(&mut self, through: i64) {
        self.through = Some(self.through.map_or(through, |known| known.max(through)));
    }

    // account for held identities and segment identifiers
    fn cost(&self) -> usize {
        1 + self.scope.as_ref().map_or(0, |scope| scope.codes.ids.len())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Vtec {
    action: VtecAction,
    event: VtecEvent,
    end: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum VtecAction {
    New,
    Continue,
    Withdraw,
    Expire,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct VtecEvent {
    office: String,
    phenomenon: String,
    significance: String,
    tracking: String,
}

struct Origin {
    event: VtecEvent,
    year: u16,
    sent: i64,
}

pub(super) struct Projected {
    pub advisories: Vec<Value>,
    pub fresh_until: i64,
}

impl Snapshot {
    /// decode a complete snapshot and retain only membership in this response
    pub(super) fn decode(
        bytes: &[u8],
        previous: Option<&Self>,
        now: i64
    ) -> Result<Self, Unavailable> {
        let collection: Value =
            serde_json::from_slice(bytes).map_err(|_| Unavailable::Incomplete)?;
        // reject unsupported continuations and incomplete collection framing
        if collection.get("type").and_then(Value::as_str) != Some("FeatureCollection")
            || collection
                .pointer("/pagination/next")
                .is_some_and(|next| !next.is_null())
            || collection
                .get("pagination")
                .is_some_and(|value| !value.is_null() && !value.is_object())
        {
            return Err(Unavailable::Incomplete);
        }
        let updated_at = collection
            .get("updated")
            .filter(|value| !value.is_null())
            .map(|value| {
                value
                    .as_str()
                    .and_then(iso_millis)
                    .ok_or(Unavailable::Incomplete)
            })
            .transpose()?;
        // reject a provider snapshot that moved backwards
        if matches!((updated_at, previous.and_then(|snapshot| snapshot.updated_at)), (Some(next), Some(prior)) if next < prior)
        {
            return Err(Unavailable::Incomplete);
        }
        let features = collection
            .get("features")
            .and_then(Value::as_array)
            .ok_or(Unavailable::Incomplete)?;
        let mut messages: Vec<Message> = Vec::new();
        let mut seen = BTreeMap::new();
        // collapse identical messages and flag conflicting identities
        for feature in features {
            let Some(mut message) = Message::decode(feature) else {
                continue;
            };
            // id collisions cannot establish precise evidence
            if let Some(id) = &message.id {
                // compare the complete provider feature
                if let Some(&(index, original)) = seen.get(id) {
                    let prior: &mut Message = &mut messages[index];
                    // preserve only one byte-equivalent duplicate
                    if original == feature {
                        continue;
                    }
                    prior.invalid = true;
                    message.invalid = true;
                } else {
                    seen.insert(id.clone(), (messages.len(), feature));
                }
            }
            messages.push(message);
        }
        let mut retirements = Retirements::carry(previous, now);
        let origins = reconcile(&mut messages, previous, &mut retirements, now)?;
        Ok(Self {
            messages,
            origins,
            retirements,
            updated_at
        })
    }

    /// recompute route evidence after resolving message control actions
    pub(super) fn project(
        &self,
        pair: &Pair<'_>,
        checked: i64,
        now: i64,
    ) -> Result<Projected, Unavailable> {
        let mut result = Projected {
            advisories: Vec::new(),
            fresh_until: checked + FRESH_MS,
        };
        // a regional snapshot is only eligible within its own observation window
        if now >= result.fresh_until {
            return Err(Unavailable::Source);
        }
        // validate each message only for the requested pair
        'messages: for message in &self.messages {
            // skip controlled retirements and known test artifacts
            if message.withdrawn || message.kind == MessageType::Cancel && !message.invalid {
                continue;
            }
            // an established event end is independent of cap message expiry
            if message.ended_at.is_some_and(|end| now >= end) {
                continue;
            }
            let mut coverage = std::borrow::Cow::Borrowed(&message.coverage);
            let mut cutoff = message.ended_at;
            // honor previously proved expiration when its control is absent
            for effect in &message.scheduled_retirements {
                let (Some(at), Some(scope)) = (effect.at, &effect.scope) else {
                    continue;
                };
                // ignore segments already removed by a newer control
                if !coverage.may_share_scope(scope) {
                    continue;
                }
                // preserve the existing footprint until the established end
                if now < at {
                    // this pair can rely on the segment only until that end
                    if !matches!(pair.locate(scope), Ok(None)) {
                        cutoff = Some(cutoff.map_or(at, |old| old.min(at)));
                    }
                } else {
                    match coverage.to_mut().remove_zones(scope) {
                        Some(true) => continue 'messages,
                        Some(false) => {},
                        None if matches!(pair.locate(scope), Ok(None)) => {},
                        None => return Err(Unavailable::Incomplete)
                    }
                }
            }
            let relevance = pair.locate(&coverage).map_err(|_| Unavailable::Incomplete)?;
            // scope uncertain control effects to pairs they could affect
            for scope in &message.ambiguous_scope {
                // a precise miss does not block an unrelated pair
                if !matches!(pair.locate(scope), Ok(None)) {
                    return Err(Unavailable::Incomplete);
                }
            }
            // isolate malformed or irrelevant records by geographic scope
            let Some(relevance) = relevance else { continue };
            // reject corrupted relevant records before qualification
            if message.invalid {
                return Err(Unavailable::Incomplete);
            }
            // a source-marked past hazard cannot enter the current list
            if message.properties.get("urgency").and_then(Value::as_str) == Some("Past") {
                continue;
            }
            let expires =
                required_time(&message.properties, "expires").ok_or(Unavailable::Incomplete)?;
            // expired evidence cannot imply an all clear
            if now >= expires {
                return Err(Unavailable::Incomplete);
            }
            let cutoff = cutoff.map_or(expires, |end| end.min(expires));
            let mut row = message.advisory(cutoff).ok_or(Unavailable::Incomplete)?;
            row["relevance"] = json!(relevance);
            result.fresh_until = result.fresh_until.min(cutoff);
            result.advisories.push(row);
        }
        result.advisories.sort_by(|left, right| {
            right["sentAt"]
                .as_str()
                .cmp(&left["sentAt"].as_str())
                .then_with(|| left["id"].as_str().cmp(&right["id"].as_str()))
        });
        Ok(result)
    }
}

impl Message {
    // normalize one actual public message
    fn decode(feature: &Value) -> Option<Self> {
        let properties = feature.get("properties").unwrap_or(&Value::Null);
        // discard explicit nonactual and nonpublic messages
        if matches!(
            properties.get("status").and_then(Value::as_str),
            Some("Exercise" | "System" | "Test" | "Draft")
        ) || matches!(
            properties.get("scope").and_then(Value::as_str),
            Some("Restricted" | "Private")
        ) {
            return None;
        }
        let message_type = properties.get("messageType").and_then(Value::as_str);
        let kind = match message_type {
            Some("Update") => MessageType::Update,
            Some("Cancel") => MessageType::Cancel,
            _ => MessageType::Alert,
        };
        let id = properties
            .get("id")
            .and_then(Value::as_str)
            .and_then(canonical_id)
            .map(str::to_owned);
        let sent = required_time(properties, "sent");
        let references = references(properties);
        let vtec = vtec(properties);
        let feature_id = feature.get("id").or_else(|| properties.get("@id"));
        let invalid = !matches!(message_type, Some("Alert" | "Update" | "Cancel"))
            || feature.get("type").and_then(Value::as_str) != Some("Feature")
            || feature_id
                .is_some_and(|value| value.as_str().and_then(canonical_id) != id.as_deref())
            || properties.get("status").and_then(Value::as_str) != Some("Actual")
            || properties.get("scope").and_then(Value::as_str) != Some("Public")
            || id.is_none()
            || sent.is_none()
            || references.is_err()
            || vtec.is_err();
        let mut message = Self {
            id,
            sent,
            kind,
            invalid,
            coverage: Coverage::decode(feature, properties),
            properties: properties.clone(),
            references: references.unwrap_or_default(),
            vtec: vtec.unwrap_or_default(),
            ended_at: None,
            withdrawn: false,
            ambiguous_scope: Vec::new(),
            scheduled_retirements: Vec::new()
        };
        let action = message.vtec.as_ref().map(|vtec| vtec.action);
        // qualify replacements before they can prove a reference chain
        if kind != MessageType::Cancel
            && (matches!(action, Some(VtecAction::Expire | VtecAction::Withdraw))
                || kind == MessageType::Update && !message.references.is_empty())
            && !message.valid_replacement()
        {
            message.invalid = true;
        }
        Some(message)
    }

    // bind controls to one publication and its actual issuance
    fn reference(&self) -> Option<Reference> {
        Some(Reference { id: self.id.clone()?, sent: self.sent? })
    }

    // retain retirement proof through the longer known validity boundary
    fn retirement_through(&self, at: Option<i64>) -> Option<i64> {
        let timing = self.timing()?;
        [
            Some(timing.expires),
            timing.ends,
            self.vtec.as_ref().and_then(|vtec| vtec.end),
            at
        ]
        .into_iter()
        .flatten()
        .max()
    }

    // share timing qualification between presentation and supersession
    fn timing(&self) -> Option<MessageTimes> {
        let sent = self.sent?;
        let effective = required_time(&self.properties, "effective")?;
        let expires = required_time(&self.properties, "expires")?;
        let onset = optional_time(&self.properties, "onset")?;
        let ends = optional_time(&self.properties, "ends")?;
        (expires > sent && effective < expires).then_some(MessageTimes {
            sent,
            effective,
            expires,
            onset,
            ends
        })
    }

    // require displayable evidence before superseding any known publication
    fn valid_replacement(&self) -> bool {
        self.timing().is_some()
            && self.coverage.can_replace()
            && bounded_text(&self.properties, "event", 256)
                .is_some_and(|event| !event.trim().is_empty())
    }

    // remove a proved scope while retaining uncertainty for an unclippable footprint
    fn retire(&mut self, scope: Option<&Coverage>) {
        let Some(scope) = scope else {
            self.withdrawn = true;
            return;
        };
        // an already removed segment cannot make remaining geography ambiguous
        if self.coverage.may_share_scope(scope) {
            match self.coverage.remove_zones(scope) {
                Some(true) => self.withdrawn = true,
                Some(false) => {},
                None => self.ambiguous_scope.push(scope.clone())
            }
        }
    }

    // preserve official text and separately qualified times
    fn advisory(&self, display_until: i64) -> Option<Value> {
        let source = &self.properties;
        let id = self.id.as_ref()?;
        let event = bounded_text(source, "event", 256).filter(|value| !value.trim().is_empty())?;
        let MessageTimes { sent, effective, expires, onset, ends } = self.timing()?;
        let headline = bounded_text(source, "headline", 2_048)
            .filter(|value| !value.is_empty())
            .unwrap_or(event);
        let description = bounded_text(source, "description", 20_000).unwrap_or("");
        let instruction =
            bounded_text(source, "instruction", 12_000).filter(|value| !value.is_empty());
        let area = bounded_text(source, "areaDesc", 12_000).unwrap_or("");
        Some(json!({
            "id": id,
            "event": event,
            "headline": headline,
            "area": area,
            "description": description,
            "instruction": instruction,
            "severity": bounded_text(source, "severity", 32).unwrap_or("Unknown"),
            "urgency": bounded_text(source, "urgency", 32).unwrap_or("Unknown"),
            "certainty": bounded_text(source, "certainty", 32).unwrap_or("Unknown"),
            "sentAt": weather_wire_timestamp(sent)?,
            "effectiveAt": weather_wire_timestamp(effective)?,
            "expiresAt": weather_wire_timestamp(expires)?,
            "displayUntil": weather_wire_timestamp(display_until)?,
            "onsetAt": onset.and_then(weather_wire_timestamp),
            "endsAt": ends.and_then(weather_wire_timestamp),
            "url": format!("https://api.weather.gov/alerts/{id}"),
        }))
    }
}

// apply cap reference controls and proved vtec controls
fn reconcile(
    messages: &mut [Message],
    previous: Option<&Snapshot>,
    retirements: &mut Retirements,
    now: i64
) -> Result<BTreeMap<String, Origin>, Unavailable> {
    let indices = messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| Some((message.id.clone()?, index)))
        .collect::<BTreeMap<_, _>>();
    let mut chronological = (0..messages.len()).collect::<Vec<_>>();
    chronological.sort_by_key(|&index| messages[index].sent);
    let mut origins = BTreeMap::<String, Origin>::new();
    // carry bounded evidence to the latest snapshot only for exact ids
    for &index in &chronological {
        let message = &messages[index];
        let (Some(vtec), Some(id), Some(sent)) = (&message.vtec, &message.id, message.sent) else {
            continue;
        };
        // malformed messages cannot prove an identity
        if message.invalid {
            continue;
        }
        let mut years = BTreeSet::new();
        // use the original UTC issuance date
        if vtec.action == VtecAction::New {
            years.extend(
                weather_wire_timestamp(sent).and_then(|date| date.get(..4)?.parse::<u16>().ok()),
            );
        }
        // inherit only known exact-message identities
        if let Some(origin) = previous.and_then(|snapshot| snapshot.origins.get(id))
            && origin.event == vtec.event
            && origin.sent == sent
        {
            years.insert(origin.year);
        }
        // follow explicit older reference links
        for reference in &message.references {
            // source identifiers are qualified by their issuance
            if reference.sent >= sent
                || indices
                    .get(&reference.id)
                    .is_some_and(|&prior| messages[prior].sent != Some(reference.sent))
            {
                continue;
            }
            let identity = origins
                .get(&reference.id)
                .or_else(|| previous.and_then(|snapshot| snapshot.origins.get(&reference.id)));
            // the base event must also agree
            if let Some(origin) = identity
                && origin.event == vtec.event
                && origin.sent == reference.sent
            {
                years.insert(origin.year);
            }
        }
        // never guess between contradictory years
        if years.len() == 1 {
            origins.insert(
                id.clone(),
                Origin {
                    event: vtec.event.clone(),
                    year: *years.first().expect("one year"),
                    sent,
                },
            );
        }
    }
    let previous_messages = previous
        .into_iter()
        .flat_map(|snapshot| &snapshot.messages)
        .filter_map(|message| Some((message.reference()?, message)))
        .collect::<BTreeMap<_, _>>();
    // restore retired scope before processing newly observed controls
    for message in &mut *messages {
        // conflicting representations cannot reuse precise retirement geography
        if message.invalid {
            continue;
        }
        let Some(key) = message.reference() else { continue };
        let Some(held) = retirements.by_message.get_mut(&key) else { continue };
        // keep the card until a scheduled retirement actually takes effect
        for effect in held {
            // a returning publication supplies its own validity window
            if effect.through.is_none() && let Some(through) = message.retirement_through(None) {
                effect.bind_lifetime(through);
            }
            // store future transitions for the next pair projection
            if effect.at.is_some_and(|at| now < at) {
                message.scheduled_retirements.push(effect.clone());
            } else {
                message.retire(effect.scope.as_ref());
            }
        }
    }
    // cap control and vtec actions are ordered by issuance
    for index in chronological {
        // inconsistent controls cannot retire other evidence
        if messages[index].invalid {
            continue;
        }
        let Some(sent) = messages[index].sent else {
            continue;
        };
        let controls = messages[index].vtec.clone();
        let has_vtec_control = controls
            .as_ref()
            .is_some_and(|vtec| matches!(vtec.action, VtecAction::Withdraw | VtecAction::Expire));
        let cancel = messages[index].kind == MessageType::Cancel;
        let update = messages[index].kind == MessageType::Update && !has_vtec_control;
        // only a qualified replacement may retire an exact referenced publication
        if cancel || update && !messages[index].references.is_empty() {
            // each reference retires only its own exact publication
            for reference in messages[index].references.clone() {
                // only an earlier exact issuance can be retired
                if reference.sent >= sent {
                    continue;
                }
                let target = indices
                    .get(&reference.id)
                    .copied()
                    .filter(|&prior| messages[prior].sent == Some(reference.sent));
                let known = target.map(|target| &messages[target])
                    .or_else(|| previous_messages.get(&reference).copied());
                // retain a known lifetime or a bounded pending cancellation
                if let Some(prior) = known && prior.retirement_through(None).is_some() {
                    retirements.remember(prior, None, None, now)?;
                } else if cancel {
                    retirements.remember_pending(reference)?;
                }
                // retire the exact publication in this collection immediately
                if let Some(target) = target {
                    messages[target].withdrawn = true;
                }
            }
        }
        // cancellation messages never enter the presented hazard list
        if cancel {
            continue;
        }
        let Some(vtec) = controls.filter(|_| has_vtec_control) else {
            continue;
        };
        let identity = messages[index].id.as_ref().and_then(|id| origins.get(id));
        let scope = messages[index].coverage.clone();
        // require an older publication from the same possible segment
        let candidate_scope = |candidate: &Message| {
            candidate.sent.is_some_and(|prior| prior < sent)
                && !candidate.withdrawn
                && candidate.kind != MessageType::Cancel
                && candidate.vtec.as_ref().is_some_and(|old| old.event == vtec.event)
                && candidate.coverage.may_share_scope(&scope)
        };
        let candidates = messages
            .iter()
            .enumerate()
            .filter(|(_, candidate)| candidate_scope(candidate))
            .map(|(target, _)| target)
            .collect::<Vec<_>>();
        let absent = previous_messages
            .iter()
            .filter(|(key, candidate)| {
                candidate_scope(candidate)
                    && !indices
                        .get(&key.id)
                        .is_some_and(|&target| messages[target].sent == Some(key.sent))
            })
            .collect::<Vec<_>>();
        // a standalone withdrawal never becomes a weather card
        if vtec.action == VtecAction::Withdraw && candidates.is_empty() && absent.is_empty() {
            messages[index].withdrawn = true;
            continue;
        }
        // only proved event identities can change other messages
        if identity.is_none()
            || !scope.has_certain_zones()
            || !scope.can_replace()
            || vtec.action == VtecAction::Expire && vtec.end.is_none()
        {
            messages[index].invalid = true;
            continue;
        }
        let at = vtec.end.filter(|_| vtec.action == VtecAction::Expire);
        let scope = Coverage::for_zones(scope.codes.ids);
        // remember the established control even when an older publication is absent
        for (key, candidate) in absent {
            let other = previous.and_then(|snapshot| snapshot.origins.get(&key.id));
            // a reused tracking number in another year cannot retire this publication
            if same_origin(identity, other) && candidate.coverage.has_certain_zones() {
                let segment = retired_segment(candidate, &scope);
                retirements.remember(candidate, at, Some(segment), now)?;
            }
        }
        // retire only covered segments of the same tracked event
        for target in candidates {
            let other = messages[target].id.as_ref().and_then(|id| origins.get(id));
            // preserve independent issuances and uncertain segment attribution
            if same_origin(identity, other) && messages[target].coverage.has_certain_zones() {
                let segment = retired_segment(&messages[target], &scope);
                retirements.remember(&messages[target], at, Some(segment.clone()), now)?;
                messages[target].retire(Some(&segment));
            } else if other.is_none() || same_origin(identity, other) {
                messages[target].ambiguous_scope.push(scope.clone());
            }
        }
        match vtec.action {
            VtecAction::Withdraw => messages[index].withdrawn = true,
            VtecAction::Expire => messages[index].ended_at = vtec.end,
            _ => {}
        }
    }
    Ok(origins)
}

// compare event tracking in the original issuance year
fn same_origin(left: Option<&Origin>, right: Option<&Origin>) -> bool {
    matches!(
        (left, right),
        (Some(left), Some(right)) if left.year == right.year && left.event == right.event
    )
}

// retain only the intersection with the affected publication
fn retired_segment(message: &Message, scope: &Coverage) -> Coverage {
    Coverage::for_zones(
        message.coverage.codes.ids.intersection(&scope.codes.ids).cloned().collect()
    )
}

// parse a closed canonical cap identifier
fn canonical_id(value: &str) -> Option<&str> {
    let id = value
        .strip_prefix("https://api.weather.gov/alerts/")
        .unwrap_or(value);
    (id.starts_with("urn:oid:")
        && id.len() <= 200
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'-')))
    .then_some(id)
}

// retain cap references without inventing an event identity
fn references(properties: &Value) -> Result<Vec<Reference>, ()> {
    let mut result = Vec::new();
    // carry the structured official references
    if let Some(values) = properties.get("references") {
        // a malformed reference set cannot establish retirement
        for value in values.as_array().ok_or(())? {
            let id = value
                .get("identifier")
                .or_else(|| value.get("@id"))
                .and_then(Value::as_str)
                .and_then(canonical_id)
                .ok_or(())?;
            let sent = required_time(value, "sent").ok_or(())?;
            result.push(Reference {
                id: id.to_owned(),
                sent,
            });
        }
    }
    // retain older links supplied as original cap reference triples
    if let Some(values) = properties.pointer("/parameters/expiredReferences") {
        // each value may contain multiple reference triples
        for value in values.as_array().ok_or(())? {
            // parse sender identifier and timestamp
            for entry in value.as_str().ok_or(())?.split_whitespace() {
                let mut segments = entry.split(',');
                let _sender = segments
                    .next()
                    .filter(|value| !value.is_empty())
                    .ok_or(())?;
                let id = segments.next().and_then(canonical_id).ok_or(())?;
                let sent = segments.next().and_then(iso_millis).ok_or(())?;
                // reject extra fields
                if segments.next().is_some() {
                    return Err(());
                }
                result.push(Reference {
                    id: id.to_owned(),
                    sent,
                });
            }
        }
    }
    Ok(result)
}

// reject flattened ambiguous action or segment sets
fn vtec(properties: &Value) -> Result<Option<Vtec>, ()> {
    let Some(values) = properties.pointer("/parameters/VTEC") else {
        return Ok(None);
    };
    let mut result = None;
    // only a single proved effect can own one cap feature
    for entry in values.as_array().ok_or(())? {
        let raw = entry
            .as_str()
            .and_then(|value| value.strip_prefix('/'))
            .and_then(|value| value.strip_suffix('/'))
            .ok_or(())?;
        let parts = raw.split('.').collect::<Vec<_>>();
        let [
            class,
            action,
            office,
            phenomenon,
            significance,
            tracking,
            interval,
        ] = parts.as_slice()
        else {
            return Err(());
        };
        // accept only operational tracking identities
        if *class != "O"
            || office.len() != 4
            || phenomenon.len() != 2
            || significance.len() != 1
            || tracking.len() != 4
            || !tracking.bytes().all(|byte| byte.is_ascii_digit())
            || ![office, phenomenon, significance]
                .iter()
                .all(|field| field.bytes().all(|byte| byte.is_ascii_uppercase()))
        {
            return Err(());
        }
        let action = match *action {
            "NEW" => VtecAction::New,
            "CAN" | "UPG" => VtecAction::Withdraw,
            "EXP" => VtecAction::Expire,
            "CON" | "EXA" | "EXT" | "EXB" | "COR" | "ROU" => VtecAction::Continue,
            _ => return Err(()),
        };
        let (_, end) = interval.split_once('-').ok_or(())?;
        let value = Vtec {
            action,
            event: VtecEvent {
                office: (*office).to_owned(),
                phenomenon: (*phenomenon).to_owned(),
                significance: (*significance).to_owned(),
                tracking: (*tracking).to_owned(),
            },
            end: vtec_end(end),
        };
        // multiple distinct lines do not identify their areas
        if result.as_ref().is_some_and(|previous| previous != &value) {
            return Err(());
        }
        result = Some(value);
    }
    Ok(result)
}

// decode the official utc event ending field
fn vtec_end(value: &str) -> Option<i64> {
    // zero date indicates no established ending instant
    if value == "000000T0000Z"
        || !value.is_ascii()
        || value.len() != 12
        || value.as_bytes()[6] != b'T'
        || value.as_bytes()[11] != b'Z'
    {
        return None;
    }
    iso_millis(&format!(
        "20{}-{}-{}T{}:{}:00Z",
        &value[..2],
        &value[2..4],
        &value[4..6],
        &value[7..9],
        &value[9..11]
    ))
}

// bound displayed provider fields
fn bounded_text<'a>(source: &'a Value, key: &str, max: usize) -> Option<&'a str> {
    source.get(key)?.as_str().filter(|value| value.len() <= max)
}

// require an explicitly zoned source instant
fn required_time(source: &Value, key: &str) -> Option<i64> {
    iso_millis(source.get(key)?.as_str()?)
}

// allow absent optional timing while detecting invalid values
fn optional_time(source: &Value, key: &str) -> Option<Option<i64>> {
    match source.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => iso_millis(value.as_str()?).map(Some),
    }
}

// admit only an explicitly zoned provider timestamp
pub(super) fn iso_millis(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    // constrain the shared parser to canonical source timestamps
    if !value.is_ascii()
        || !(20..=35).contains(&bytes.len())
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || ![0..4, 5..7, 8..10, 11..13, 14..16, 17..19]
            .iter()
            .all(|range| bytes[range.clone()].iter().all(u8::is_ascii_digit))
    {
        return None;
    }
    let date = &value[..10];
    let HeaderDate::UtcMillis(day) = parse_header_date(Some(date)) else {
        return None;
    };
    // reject normalized invalid dates
    if weather_wire_timestamp(day)?.get(..10) != Some(date) {
        return None;
    }
    let offset_start = bytes[19..]
        .iter()
        .position(|byte| matches!(byte, b'Z' | b'+' | b'-'))?
        + 19;
    let fraction = &bytes[19..offset_start];
    let offset = &bytes[offset_start..];
    // allow strict fractional seconds and an explicit utc offset
    if (!fraction.is_empty()
        && (fraction[0] != b'.'
            || fraction.len() < 2
            || !fraction[1..].iter().all(u8::is_ascii_digit)))
        || (offset != b"Z"
            && (offset.len() != 6
                || !matches!(offset[0], b'+' | b'-')
                || offset[3] != b':'
                || !offset[1..3]
                    .iter()
                    .chain(&offset[4..])
                    .all(u8::is_ascii_digit)))
        || &value[11..13] > "23"
        || &value[14..16] > "59"
        || &value[17..19] > "59"
    {
        return None;
    }
    match parse_header_date(Some(value)) {
        HeaderDate::UtcMillis(at) => Some(at),
        _ => None,
    }
}

#[cfg(test)]
#[path = "nws_alerts_tests.rs"]
mod tests;
