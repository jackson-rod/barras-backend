//! What the OpenAPI document says of the realtime gateway (spec §8): the schemas of its frames
//! join `components.schemas`, so that the app's generated types cover them, and `x-realtime`, at
//! the root, describes its route, whose 101 no operation can.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use utoipa::openapi::extensions::Extensions;
use utoipa::openapi::schema::{AdditionalProperties, AllOf, AnyOf, ArrayItems, OneOf, Schema};
use utoipa::openapi::{Components, OpenApi, RefOr};

use crate::openapi::{COMMON_ERROR_CODES, SCHEMA_REFERENCE, X_COMMON_ERROR_CODES};

/// The root extension that holds the [`RealtimeDescription`].
pub(crate) const X_REALTIME: &str = "x-realtime";

/// What `x-realtime` says of the realtime gateway. Each event and frame is named by its schema,
/// which `components.schemas` must hold: `metadata_problems` fails a name it lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeDescription {
    /// The path the gateway's route is served at, written whole: `/api/v1/realtime`.
    pub path: String,
    /// The channels a connection can be on, each with the schemas of the events it carries.
    pub channels: Vec<RealtimeChannel>,
    /// The schemas of the frames a client sends.
    pub client_frames: Vec<String>,
    /// Each code the gateway closes a socket with, and what it means.
    pub close_codes: Vec<CloseCode>,
    /// The codes of the upgrade request's own error answers, such as a rate limit's, without
    /// the codes common to every route: written sorted, each once, as `x-error-codes` is.
    /// `metadata_problems` fails a common code here.
    pub error_codes: Vec<String>,
}

/// A channel of the realtime gateway, such as `market:{symbol}`, and the schemas of the events
/// it carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeChannel {
    pub name: String,
    pub events: Vec<String>,
}

/// A code the gateway closes a socket with (RFC 6455 §7.4), and what it means to the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseCode {
    pub code: u16,
    pub meaning: String,
}

impl RealtimeDescription {
    /// The description `document` holds as `x-realtime`, read back; `None` when it holds none.
    pub(crate) fn of(document: &OpenApi) -> Option<Result<Self, serde_json::Error>> {
        let value = document.extensions.as_ref()?.get(X_REALTIME)?;
        Some(Self::deserialize(value))
    }

    /// Every schema it names, events and client frames, sorted, each once.
    fn schema_names(&self) -> BTreeSet<&str> {
        let events = self.channels.iter().flat_map(|channel| &channel.events);
        events
            .chain(&self.client_frames)
            .map(String::as_str)
            .collect()
    }
}

/// Adds `schemas`, those of the realtime gateway's frames, to `components.schemas` of
/// `document`, and `description` to its root as `x-realtime`. `components.schemas` is a map, so
/// a schema whose name it already holds with another shape would replace the other silently:
/// one problem in `problems` for each such name, as `ApiRouter` records for a route's schemas.
/// Then one for each reference in a given schema to a schema the document lacks, such as the
/// one `T::schema()` leaves without `T::schemas()`.
pub(crate) fn document_realtime(
    document: &mut OpenApi,
    schemas: Vec<(String, RefOr<Schema>)>,
    mut description: RealtimeDescription,
    problems: &mut Vec<String>,
) {
    let references: BTreeSet<(String, String)> = schemas
        .iter()
        .flat_map(|(name, schema)| {
            let mut found = Vec::new();
            references_in(schema, &mut found);
            found
                .into_iter()
                .map(move |reference| (name.clone(), reference.to_owned()))
        })
        .collect();
    let components = document.components.get_or_insert_with(Components::new);
    let mut clashes = BTreeSet::new();
    for (name, schema) in schemas {
        match components.schemas.get(&name) {
            Some(held) if *held != schema => {
                clashes.insert(name);
            }
            Some(_) => {}
            None => {
                components.schemas.insert(name, schema);
            }
        }
    }
    problems.extend(clashes.into_iter().map(|name| {
        format!("the realtime gateway brings a schema {name} unlike the one of that name")
    }));
    let held = &components.schemas;
    let lacked = references.into_iter().filter(|(_, reference)| {
        !reference
            .strip_prefix(SCHEMA_REFERENCE)
            .is_some_and(|name| held.contains_key(name))
    });
    problems.extend(lacked.map(|(name, reference)| {
        format!("the realtime schema {name} refers to {reference}, which components.schemas lacks")
    }));
    description.error_codes.sort_unstable();
    description.error_codes.dedup();
    match serde_json::to_value(&description) {
        Ok(value) => {
            let extensions = document.extensions.get_or_insert_with(Extensions::default);
            extensions.insert(X_REALTIME.to_owned(), value);
        }
        Err(error) => problems.push(format!("{X_REALTIME} could not be written: {error}")),
    }
}

/// Every reference in `schema`: itself, or one a schema it holds has, at any depth.
fn references_in<'a>(schema: &'a RefOr<Schema>, found: &mut Vec<&'a str>) {
    match schema {
        RefOr::Ref(reference) => found.push(&reference.ref_location),
        RefOr::T(schema) => references_held_by(schema, found),
    }
}

/// Every reference in the schemas that `schema` holds, at any depth: a composite's parts, an
/// object's properties, the values and the names of its map, an array's items, and the schema
/// of a content.
fn references_held_by<'a>(schema: &'a Schema, found: &mut Vec<&'a str>) {
    // utoipa's `Schema` may gain variants: one it does not have yet is read as holding none.
    let parts: &[RefOr<Schema>] = match schema {
        Schema::OneOf(OneOf { items, .. })
        | Schema::AllOf(AllOf { items, .. })
        | Schema::AnyOf(AnyOf { items, .. }) => items,
        _ => &[],
    };
    for part in parts {
        references_in(part, found);
    }
    if let Schema::Object(object) = schema {
        for property in object.properties.values() {
            references_in(property, found);
        }
        if let Some(AdditionalProperties::RefOr(values)) = object.additional_properties.as_deref() {
            references_in(values, found);
        }
        if let Some(names) = &object.property_names {
            references_held_by(names, found);
        }
        if let Some(content) = &object.content_schema {
            references_in(content, found);
        }
    }
    if let Schema::Array(array) = schema {
        if let ArrayItems::RefOrSchema(items) = &array.items {
            references_in(items, found);
        }
        for item in &array.prefix_items {
            references_held_by(item, found);
        }
        if let Some(content) = &array.content_schema {
            references_in(content, found);
        }
    }
}

/// What `x-realtime` of `document` gets wrong, one line each: each schema it names that
/// `components.schemas` lacks, then each code of its `errorCodes` that `x-common-error-codes`
/// lists, as an operation's `x-error-codes` may not. Or the one line of an `x-realtime` that
/// cannot be read; none without `x-realtime`.
pub(crate) fn description_problems(document: &OpenApi) -> Vec<String> {
    let Some(described) = RealtimeDescription::of(document) else {
        return Vec::new();
    };
    let Ok(described) = described else {
        return vec![format!("{X_REALTIME} is not a realtime description")];
    };
    let held = document
        .components
        .as_ref()
        .map(|components| &components.schemas);
    let lacked = described
        .schema_names()
        .into_iter()
        .filter(|name| !held.is_some_and(|held| held.contains_key(*name)))
        .map(|name| {
            format!("{X_REALTIME} names the schema {name}, which components.schemas lacks")
        });
    let common = described
        .error_codes
        .iter()
        .filter(|code| COMMON_ERROR_CODES.contains(&code.as_str()))
        .map(|code| format!("{X_REALTIME}: errorCodes repeats {code} of {X_COMMON_ERROR_CODES}"));
    lacked.chain(common).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description() -> RealtimeDescription {
        RealtimeDescription {
            path: "/api/v1/realtime".to_owned(),
            channels: vec![
                RealtimeChannel {
                    name: "user:{id}".to_owned(),
                    events: vec!["PlanChanged".to_owned(), "GoalReached".to_owned()],
                },
                RealtimeChannel {
                    name: "trends".to_owned(),
                    events: vec!["TrendsChanged".to_owned(), "PlanChanged".to_owned()],
                },
            ],
            client_frames: vec!["ClientFrame".to_owned()],
            close_codes: vec![CloseCode {
                code: 4008,
                meaning: "the connection fell too far behind".to_owned(),
            }],
            error_codes: vec!["RATE_LIMITED".to_owned()],
        }
    }

    #[test]
    fn the_schema_names_are_the_events_and_the_client_frames_sorted_and_each_once() {
        let description = description();

        let names: Vec<&str> = description.schema_names().into_iter().collect();

        assert_eq!(
            names,
            ["ClientFrame", "GoalReached", "PlanChanged", "TrendsChanged"]
        );
    }

    #[test]
    fn a_document_without_x_realtime_holds_no_description() {
        let document = OpenApi::default();

        assert!(RealtimeDescription::of(&document).is_none());
        assert_eq!(description_problems(&document), Vec::<String>::new());
    }
}
