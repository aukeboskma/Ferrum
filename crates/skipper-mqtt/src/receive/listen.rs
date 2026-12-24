//! What is published on a broker, so that an engineer can pick values instead of typing
//! topics.

use super::connection::{ConnectError, Connection, Net};
use super::value::switch;
use super::ReceiveLink;
use serde::Serialize;
use serde_json::Value as Json;
use skipper_core::DataType;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::time::Instant;

const MAX_TOPICS: usize = 1000;
const MAX_FIELDS: usize = 200;
const MAX_ITEMS: usize = 20;

/// One value in the messages of a topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Seen {
    /// Path in a JSON message; empty = the whole message.
    pub field: String,
    pub value: String,
    /// The type that fits what was seen.
    pub data_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Topic {
    pub topic: String,
    pub messages: u32,
    pub values: Vec<Seen>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Heard {
    pub topics: Vec<Topic>,
    /// There are more topics than fit.
    pub more: bool,
}

/// Listen to the topics that match `filter` (`#` = all) for some time.
pub async fn listen(
    link: &ReceiveLink,
    filter: &str,
    time: Duration,
) -> Result<Heard, ConnectError> {
    let mut c = Connection::open(link)?;
    let mut found: BTreeMap<String, (u32, Vec<Seen>)> = BTreeMap::new();
    let mut more = false;
    // Connecting has its own time limits; the time to listen starts after that.
    let mut until = Instant::now() + time + Duration::from_secs(10);
    while let Ok(e) = tokio::time::timeout_at(until, c.next()).await {
        match e {
            Net::Up => {
                until = Instant::now() + time;
                let filter = [filter.to_string()];
                c.subscribe(&filter).await.map_err(|text| ConnectError {
                    code: "closed",
                    text,
                })?;
            }
            Net::Subscribed(accepted) => {
                if accepted.contains(&false) {
                    return Err(ConnectError {
                        code: "filter",
                        text: format!("the broker refuses `{filter}`"),
                    });
                }
            }
            Net::Message { topic, payload } => {
                if !found.contains_key(&topic) && found.len() >= MAX_TOPICS {
                    more = true;
                    continue;
                }
                let (n, seen) = found.entry(topic).or_default();
                *n += 1;
                for s in values(&payload) {
                    match seen.iter().position(|o| o.field == s.field) {
                        Some(i) => seen[i] = s,
                        None if seen.len() < MAX_FIELDS => seen.push(s),
                        None => {}
                    }
                }
            }
            Net::Down(e) => return Err(e),
        }
    }
    c.close().await;
    let topics = found.into_iter().map(|(topic, (messages, values))| Topic {
        topic,
        messages,
        values,
    });
    Ok(Heard {
        topics: topics.collect(),
        more,
    })
}

/// Everything in a message that can be a tag.
pub fn values(payload: &[u8]) -> Vec<Seen> {
    let mut out = Vec::new();
    match serde_json::from_slice::<Json>(payload) {
        Ok(j) => collect(&j, String::new(), 0, &mut out),
        Err(_) => match std::str::from_utf8(payload) {
            Ok(t) if t.trim().is_empty() => {}
            Ok(t) => out.push(seen(String::new(), t, text_type(t))),
            Err(_) => out.push(Seen {
                field: String::new(),
                value: format!("({} bytes)", payload.len()),
                data_type: String::new(),
            }),
        },
    }
    out
}

fn collect(j: &Json, path: String, depth: usize, out: &mut Vec<Seen>) {
    if out.len() >= MAX_FIELDS {
        return;
    }
    let below = |name: &str| match path.as_str() {
        "" => name.to_string(),
        p => format!("{p}.{name}"),
    };
    match j {
        Json::Object(o) if depth < 8 => {
            for (k, v) in o.iter().filter(|(k, _)| !k.trim().is_empty()) {
                collect(v, below(k), depth + 1, out);
            }
        }
        Json::Array(a) if depth < 8 => {
            for (i, v) in a.iter().take(MAX_ITEMS).enumerate() {
                collect(v, below(&i.to_string()), depth + 1, out);
            }
        }
        Json::String(s) => out.push(seen(path, s, text_type(s))),
        Json::Number(n) => out.push(seen(path, &n.to_string(), number_type(n.as_f64()))),
        Json::Bool(b) => out.push(seen(path, &b.to_string(), DataType::Bool)),
        // Without a value there is no telling which type it has; most are measurements.
        Json::Null => out.push(seen(path, "null", DataType::Real)),
        _ => out.push(seen(path, &j.to_string(), DataType::String(254))),
    }
}

fn seen(field: String, value: &str, data_type: DataType) -> Seen {
    Seen {
        field,
        value: value.chars().take(80).collect(),
        data_type: data_type.to_string(),
    }
}

/// A sensor that sends 21 now may send 21.5 next, so REAL unless it would lose digits.
fn number_type(f: Option<f64>) -> DataType {
    match f {
        Some(f) if f.fract() == 0.0 && f.abs() > 16_777_216.0 && f.abs() < 2_147_483_648.0 => {
            DataType::DInt
        }
        _ => DataType::Real,
    }
}

fn text_type(s: &str) -> DataType {
    if switch(s).is_some() {
        return DataType::Bool;
    }
    if let Some(f) = s.trim().parse::<f64>().ok().filter(|f| f.is_finite()) {
        return number_type(Some(f));
    }
    DataType::String(if s.chars().count() <= 80 { 80 } else { 254 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(payload: &str) -> Vec<(String, String, String)> {
        let v = values(payload.as_bytes()).into_iter();
        v.map(|s| (s.field, s.value, s.data_type)).collect()
    }

    fn row(a: &str, b: &str, c: &str) -> (String, String, String) {
        (a.into(), b.into(), c.into())
    }

    #[test]
    fn a_message_as_a_list_of_values() {
        assert_eq!(list("21.5"), [row("", "21.5", "REAL")]);
        assert_eq!(list("ON"), [row("", "ON", "BOOL")]);
        assert_eq!(list("open"), [row("", "open", "STRING[80]")]);
        assert_eq!(
            list(r#"{"t":21,"n":123456789,"s":[{"on":true}],"x":{}}"#),
            [
                row("n", "123456789", "DINT"),
                row("s.0.on", "true", "BOOL"),
                row("t", "21", "REAL"),
            ]
        );
        assert!(list("").is_empty());
        assert_eq!(values(&[0xff, 0xd8])[0].data_type, "");
    }
}
