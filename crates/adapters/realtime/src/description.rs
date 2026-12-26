//! What the OpenAPI document says of the gateway (spec §8): the schemas of its frames, for
//! `components.schemas`, and its description, for `x-realtime`. The HTTP adapter has types of
//! its own for both, and adapters do not depend on each other, so `barras-api` hands these over:
//! the schemas as they are, and the description field by field.

use utoipa::openapi::RefOr;
use utoipa::openapi::schema::Schema;
use utoipa::{PartialSchema, ToSchema};

use crate::close::CloseReason;
use crate::events::{
    ErrorEvent, ReadyEvent, RealtimeEvent, ResyncEvent, TickEvent, TrendEvent, UserEventFrame,
};
use crate::frames::ClientFrame;
use crate::module_events::EntitlementsChangedEvent;

/// The path of the gateway's route, which the HTTP adapter serves it at.
pub const PATH: &str = "/api/v1/realtime";

/// The error code of a refused upgrade: the HTTP adapter's safety net writes it from the
/// gateway's bare 429, with its `Retry-After` (spec §6.1).
const RATE_LIMITED: &str = "RATE_LIMITED";

/// What `x-realtime` says of the gateway. Each event and frame is named by its schema, which
/// [`schemas`] holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayDescription {
    /// The path the gateway's route is served at, written whole.
    pub path: String,
    /// The channels a connection can be on, each with the schemas of the events it carries.
    pub channels: Vec<ChannelDescription>,
    /// The schemas of the frames a client sends.
    pub client_frames: Vec<String>,
    /// Each code the gateway closes a socket with, and what it means.
    pub close_codes: Vec<CloseCodeDescription>,
    /// The codes of the upgrade request's own error answers.
    pub error_codes: Vec<String>,
}

/// A channel, such as `market:{symbol}`, and the schemas of the events it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDescription {
    pub name: String,
    pub events: Vec<String>,
}

/// A code the gateway closes a socket with (RFC 6455 §7.4), and what it means to the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseCodeDescription {
    pub code: u16,
    pub meaning: String,
}

/// The description of the gateway. `user:{id}` lists the events the gateway itself sends there,
/// and `UserEvent`, the envelope every event of the user's own shares, whose `id` alone a client
/// resumes from, and then each event a module sends a user.
pub fn description() -> GatewayDescription {
    let channel = |name: &str, events: &[String]| ChannelDescription {
        name: name.to_owned(),
        events: events.to_vec(),
    };
    GatewayDescription {
        path: PATH.to_owned(),
        channels: vec![
            channel(
                "user:{id}",
                &[
                    ReadyEvent::name().into_owned(),
                    ErrorEvent::name().into_owned(),
                    ResyncEvent::name().into_owned(),
                    UserEventFrame::name().into_owned(),
                    EntitlementsChangedEvent::name().into_owned(),
                ],
            ),
            channel("market:{symbol}", &[TickEvent::name().into_owned()]),
            channel("trends", &[TrendEvent::name().into_owned()]),
        ],
        client_frames: vec![ClientFrame::name().into_owned()],
        close_codes: close_codes(),
        error_codes: vec![RATE_LIMITED.to_owned()],
    }
}

/// Each code the gateway closes a socket with, once, with what it means: the meanings of its
/// reasons, one after the other, for the reasons that share 1008.
fn close_codes() -> Vec<CloseCodeDescription> {
    let mut described: Vec<CloseCodeDescription> = Vec::new();
    for reason in CloseReason::ALL {
        match described.last_mut() {
            Some(last) if last.code == reason.code() => {
                last.meaning.push(' ');
                last.meaning.push_str(reason.meaning());
            }
            _ => described.push(CloseCodeDescription {
                code: reason.code(),
                meaning: reason.meaning().to_owned(),
            }),
        }
    }
    described
}

/// The schemas of every frame the gateway sends and reads, for `components.schemas`: those each
/// type refers to, then its own, each name once.
pub fn schemas() -> Vec<(String, RefOr<Schema>)> {
    let mut schemas = Vec::new();
    RealtimeEvent::schemas(&mut schemas);
    schemas.push((RealtimeEvent::name().into_owned(), RealtimeEvent::schema()));
    UserEventFrame::schemas(&mut schemas);
    schemas.push((
        UserEventFrame::name().into_owned(),
        UserEventFrame::schema(),
    ));
    EntitlementsChangedEvent::schemas(&mut schemas);
    schemas.push((
        EntitlementsChangedEvent::name().into_owned(),
        EntitlementsChangedEvent::schema(),
    ));
    ClientFrame::schemas(&mut schemas);
    schemas.push((ClientFrame::name().into_owned(), ClientFrame::schema()));
    let mut named = std::collections::BTreeSet::new();
    schemas.retain(|(name, _)| named.insert(name.clone()));
    schemas
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::{Value, json};

    use super::*;

    /// Each schema of [`schemas`], as the document writes it, by name.
    fn written() -> Vec<(String, Value)> {
        schemas()
            .into_iter()
            .map(|(name, schema)| (name, serde_json::to_value(schema).unwrap()))
            .collect()
    }

    /// The schema of [`schemas`] named `name`, as the document writes it.
    fn written_schema(name: &str) -> Value {
        written()
            .into_iter()
            .find(|(held, _)| held == name)
            .map(|(_, schema)| schema)
            .unwrap_or_else(|| panic!("no schema {name}"))
    }

    /// Every `$ref` in `value`, at any depth.
    fn references(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                for (key, field) in fields {
                    match (key.as_str(), field) {
                        ("$ref", Value::String(reference)) => found.push(reference.clone()),
                        _ => references(field, found),
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    references(item, found);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn the_schemas_hold_every_event_and_frame_each_once() {
        let names: Vec<String> = written().into_iter().map(|(name, _)| name).collect();

        let unique: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(unique.len(), names.len(), "{names:?}");
        for expected in [
            "RealtimeEvent",
            "ReadyEvent",
            "ReadyEventType",
            "ReadyEventData",
            "ErrorEvent",
            "ErrorEventType",
            "ErrorEventData",
            "RealtimeErrorCode",
            "ResyncEvent",
            "ResyncEventType",
            "ResyncEventData",
            "TickEvent",
            "TickEventType",
            "TickEventData",
            "MarketQuote",
            "TrendEvent",
            "TrendEventType",
            "TrendsTop",
            "TrendsTopItem",
            "UserEvent",
            "ClientFrame",
        ] {
            assert!(
                unique.contains(expected),
                "{expected} is missing: {names:?}"
            );
        }
    }

    #[test]
    fn every_reference_of_a_schema_is_to_a_schema_of_the_list() {
        let written = written();
        let held: BTreeSet<String> = written
            .iter()
            .map(|(name, _)| format!("#/components/schemas/{name}"))
            .collect();

        let mut found = Vec::new();
        for (_, schema) in &written {
            references(schema, &mut found);
        }

        assert!(!found.is_empty());
        for reference in found {
            assert!(held.contains(&reference), "{reference} is not in the list");
        }
    }

    #[test]
    fn a_realtime_event_is_one_of_the_events_told_apart_by_their_type() {
        let schema = written_schema("RealtimeEvent");

        let events = [
            "ReadyEvent",
            "ErrorEvent",
            "ResyncEvent",
            "TickEvent",
            "TrendEvent",
        ];
        let one_of: Vec<Value> = events
            .iter()
            .map(|event| json!({ "$ref": format!("#/components/schemas/{event}") }))
            .collect();
        assert_eq!(schema["oneOf"], Value::Array(one_of));
        assert_eq!(schema["discriminator"]["propertyName"], "type");
        for (value, event) in ["ready", "error", "resync", "tick", "trend"]
            .iter()
            .zip(events)
        {
            assert_eq!(
                schema["discriminator"]["mapping"][value],
                format!("#/components/schemas/{event}")
            );
        }
    }

    #[test]
    fn the_reserved_types_are_those_of_the_events_the_gateway_makes() {
        let schema = written_schema("RealtimeEvent");

        let mapped: BTreeSet<&str> = schema["discriminator"]["mapping"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(mapped, BTreeSet::from(crate::RESERVED_EVENT_TYPES));
    }

    #[test]
    fn each_event_is_the_envelope_with_a_type_of_one_value() {
        for (event, value) in [
            ("ReadyEvent", "ready"),
            ("ErrorEvent", "error"),
            ("ResyncEvent", "resync"),
            ("TickEvent", "tick"),
            ("TrendEvent", "trend"),
        ] {
            let schema = written_schema(event);

            let required: BTreeSet<&str> = schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(
                required,
                BTreeSet::from(["data", "id", "ts", "type"]),
                "{event}"
            );
            assert_eq!(schema["properties"]["ts"]["format"], "date-time", "{event}");
            let kind = schema["properties"]["type"]["$ref"].as_str().unwrap();
            let kind = written_schema(kind.trim_start_matches("#/components/schemas/"));
            assert_eq!(kind["enum"], json!([value]), "{event}");
        }
    }

    /// The bridge that writes a quote, `barras-ingest`'s, has a test of the same list (BAR-34 plan
    /// R15): the two crates cannot see each other, so the list is what holds them to one shape.
    #[test]
    fn a_ticks_quote_is_a_market_quote_of_these_fields_each_a_required_string() {
        let quote = &written_schema("TickEventData")["properties"]["quote"];
        assert!(
            quote
                .to_string()
                .contains("#/components/schemas/MarketQuote"),
            "{quote}"
        );
        let schema = written_schema("MarketQuote");
        let fields = BTreeSet::from([
            "price",
            "currency",
            "change24h",
            "high24h",
            "low24h",
            "volume24h",
            "quoteVolume24h",
            "at",
        ]);

        let properties = schema["properties"].as_object().unwrap();
        let named: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
        assert_eq!(named, fields);
        let required = schema["required"].as_array().unwrap();
        let required: BTreeSet<&str> = required.iter().filter_map(Value::as_str).collect();
        assert_eq!(required, fields);
        for (name, property) in properties {
            assert_eq!(property["type"], "string", "{name}");
        }
        assert_eq!(properties["at"]["format"], "date-time");
    }

    /// The names of a schema's properties, held to be all required.
    fn required_fields(schema: &Value) -> BTreeSet<&str> {
        let properties = schema["properties"].as_object().unwrap();
        let named: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
        let required = schema["required"].as_array().unwrap();
        let required: BTreeSet<&str> = required.iter().filter_map(Value::as_str).collect();
        assert_eq!(required, named);
        named
    }

    /// The bridge that writes a top, `barras-ingest`'s, has a test of the same fields, as a quote's
    /// does.
    #[test]
    fn a_trends_data_is_a_trends_top_of_8_items_at_most() {
        let data = &written_schema("TrendEvent")["properties"]["data"];
        assert!(
            data.to_string().contains("#/components/schemas/TrendsTop"),
            "{data}"
        );
        let top = written_schema("TrendsTop");
        assert_eq!(
            required_fields(&top),
            BTreeSet::from(["computedAt", "items"])
        );
        let computed_at = &top["properties"]["computedAt"];
        assert_eq!(computed_at["type"], "string");
        assert_eq!(computed_at["format"], "date-time");
        let items = &top["properties"]["items"];
        assert_eq!(
            (&items["type"], &items["maxItems"]),
            (&json!("array"), &json!(8))
        );
        assert_eq!(items["items"]["$ref"], "#/components/schemas/TrendsTopItem");

        let item = written_schema("TrendsTopItem");
        let fields = BTreeSet::from(["instrumentId", "symbol", "score", "rank"]);
        assert_eq!(required_fields(&item), fields);
        for (name, kind) in [
            ("instrumentId", "string"),
            ("symbol", "string"),
            ("score", "integer"),
            ("rank", "integer"),
        ] {
            assert_eq!(item["properties"][name]["type"], kind, "{name}");
        }
    }

    #[test]
    fn a_users_event_is_the_envelope_with_its_own_type_its_data_and_the_id_to_resume_from() {
        let schema = written_schema("UserEvent");

        let required: BTreeSet<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(required, BTreeSet::from(["data", "id", "ts", "type"]));
        let properties = &schema["properties"];
        assert_eq!(properties["id"]["type"], "string");
        assert_eq!(properties["id"]["pattern"], "^[0-9]+-[0-9]+$");
        assert_eq!(properties["type"]["type"], "string");
        assert_eq!(properties["ts"]["format"], "date-time");
        assert_eq!(properties["data"]["type"], "object");
        let description = schema["description"].as_str().unwrap();
        assert!(description.contains("lastEventId"), "{description}");
    }

    #[test]
    fn a_users_event_takes_any_type_but_those_of_the_gateways_own_events() {
        let schema = written_schema("UserEvent");

        let reserved = crate::RESERVED_EVENT_TYPES.join("|");
        assert_eq!(
            schema["properties"]["type"]["pattern"],
            format!("^(?!(?:{reserved})$)")
        );
    }

    #[test]
    fn a_client_frame_is_one_of_three_frames_keyed_on_type() {
        let schema = written_schema("ClientFrame");

        let frames = schema["oneOf"].as_array().unwrap();
        let kinds: Vec<&Value> = frames
            .iter()
            .map(|frame| &frame["properties"]["type"]["enum"])
            .collect();
        assert_eq!(
            kinds,
            [
                &json!(["auth"]),
                &json!(["subscribe"]),
                &json!(["unsubscribe"])
            ]
        );
        assert_eq!(frames[0]["properties"]["token"]["type"], "string");
        let required = frames[0]["required"].as_array().unwrap();
        assert!(required.contains(&json!("token")), "{required:?}");
        assert!(!required.contains(&json!("lastEventId")), "{required:?}");
    }

    #[test]
    fn the_description_says_where_the_gateway_is_and_how_it_talks() {
        let description = description();

        assert_eq!(description.path, "/api/v1/realtime");
        let channels: Vec<(&str, Vec<&str>)> = description
            .channels
            .iter()
            .map(|channel| {
                let events = channel.events.iter().map(String::as_str).collect();
                (channel.name.as_str(), events)
            })
            .collect();
        assert_eq!(
            channels,
            [
                (
                    "user:{id}",
                    vec![
                        "ReadyEvent",
                        "ErrorEvent",
                        "ResyncEvent",
                        "UserEvent",
                        "EntitlementsChangedEvent"
                    ]
                ),
                ("market:{symbol}", vec!["TickEvent"]),
                ("trends", vec!["TrendEvent"]),
            ]
        );
        assert_eq!(description.client_frames, ["ClientFrame"]);
        assert_eq!(description.error_codes, ["RATE_LIMITED"]);
    }

    #[test]
    fn the_description_gives_every_close_code_its_meaning() {
        let description = description();

        let codes: Vec<u16> = description
            .close_codes
            .iter()
            .map(|close| close.code)
            .collect();
        assert_eq!(codes, [1001, 1008, 1009, 1013, 4008, 4401, 4408]);
        for close in &description.close_codes {
            assert!(!close.meaning.is_empty(), "{}", close.code);
        }
        let policy = &description.close_codes[1].meaning;
        for reason in [
            CloseReason::Unreadable,
            CloseReason::TooManyMessages,
            CloseReason::TooManyConnections,
        ] {
            assert!(policy.contains(reason.meaning()), "{policy}");
        }
    }

    #[test]
    fn the_description_names_only_schemas_of_the_list() {
        let description = description();
        let held: BTreeSet<String> = schemas().into_iter().map(|(name, _)| name).collect();

        let named = description
            .channels
            .iter()
            .flat_map(|channel| &channel.events)
            .chain(&description.client_frames);

        for name in named {
            assert!(held.contains(name), "{name} is not in the list");
        }
    }
}
