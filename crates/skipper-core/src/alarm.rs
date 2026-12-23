//! Alarm definitions, shared by the object model and the alarm engine.

use crate::Value;
use serde::{Deserialize, Serialize};

/// When an alarm is active.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Condition {
    /// Value above limit (HI, HIHI).
    Above { limit: f64 },
    /// Value below limit (LO, LOLO).
    Below { limit: f64 },
    /// Boolean (or numeric 0/1) equals `value` (discrete alarm, e.g. a fault bit).
    Equals { value: bool },
}

/// One alarm on an attribute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlarmDef {
    /// Short name, unique per attribute: `HI`, `HIHI`, `Storing`, ...
    pub name: String,
    pub condition: Condition,
    /// 1 = most urgent .. 999 = least urgent. The screens group them in a few classes, each
    /// with its own colour.
    #[serde(default = "default_priority")]
    pub priority: u16,
    /// Text for the operator. `{value}` is replaced by the current value.
    #[serde(default)]
    pub message: String,
    /// `message` in other languages (`{value}` works the same).
    #[serde(default, skip_serializing_if = "crate::i18n::Translations::is_empty")]
    pub message_i18n: crate::i18n::Translations,
    /// Hysteresis for analog alarms: return to normal only `deadband` beyond the limit.
    #[serde(default)]
    pub deadband: f64,
}

/// Least urgent priority.
pub const MAX_PRIORITY: u16 = 999;
/// Priority of an alarm that does not say.
pub const DEFAULT_PRIORITY: u16 = 500;

fn default_priority() -> u16 {
    DEFAULT_PRIORITY
}

/// Skipper used to have four priorities. What each became on the scale to 999; other
/// numbers stay as they are.
pub fn from_four_priorities(old: u16) -> u16 {
    match old {
        1 => 100,
        2 => 300,
        3 => 600,
        4 => 900,
        p => p,
    }
}

impl AlarmDef {
    /// Is the alarm condition met, given whether it is active now (for the deadband)?
    /// `None` when the value cannot be judged (wrong type).
    pub fn evaluate(&self, value: &Value, active: bool) -> Option<bool> {
        match self.condition {
            Condition::Equals { value: want } => {
                let b = match value {
                    Value::Bool(b) => *b,
                    v => v.as_f64()? != 0.0,
                };
                Some(b == want)
            }
            Condition::Above { limit } => {
                let v = value.as_f64()?;
                Some(if active {
                    v > limit - self.deadband
                } else {
                    v > limit
                })
            }
            Condition::Below { limit } => {
                let v = value.as_f64()?;
                Some(if active {
                    v < limit + self.deadband
                } else {
                    v < limit
                })
            }
        }
    }

    pub fn render(&self, value: &Value) -> String {
        self.message.replace("{value}", &Self::value_text(value))
    }

    /// The translated messages with `{value}` filled in, keyed by language.
    pub fn render_i18n(&self, value: &Value) -> crate::i18n::Translations {
        if self.message_i18n.is_empty() {
            return Default::default();
        }
        let v = Self::value_text(value);
        self.message_i18n
            .iter()
            .map(|(l, m)| (l.clone(), m.replace("{value}", &v)))
            .collect()
    }

    /// The translations of a message made by [`render`](Self::render) earlier, with the
    /// same value. Empty when the message does not come from this definition (any more).
    pub fn translate(&self, message: &str) -> crate::i18n::Translations {
        let value = match self.message.split_once("{value}") {
            None if self.message == message => "",
            Some((before, after)) => {
                let rest = message.strip_prefix(before);
                match rest.and_then(|r| r.strip_suffix(after)) {
                    Some(v) => v,
                    None => return Default::default(),
                }
            }
            None => return Default::default(),
        };
        self.message_i18n
            .iter()
            .map(|(l, m)| (l.clone(), m.replace("{value}", value)))
            .collect()
    }

    fn value_text(value: &Value) -> String {
        match value {
            // Floats: at most 2 decimals, without trailing zeros (71.65093 -> 71.65).
            Value::Real(f) => {
                let t = format!("{f:.2}");
                t.trim_end_matches('0').trim_end_matches('.').to_string()
            }
            other => other.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_with_deadband() {
        let a = AlarmDef {
            name: "HI".into(),
            condition: Condition::Above { limit: 80.0 },
            priority: 2,
            message: "Te hoog: {value}".into(),
            message_i18n: Default::default(),
            deadband: 2.0,
        };
        assert_eq!(a.evaluate(&Value::Real(80.5), false), Some(true));
        assert_eq!(
            a.evaluate(&Value::Real(79.0), true),
            Some(true),
            "inside deadband stays active"
        );
        assert_eq!(a.evaluate(&Value::Real(77.9), true), Some(false));
        assert_eq!(a.evaluate(&Value::String("x".into()), false), None);
        assert_eq!(a.render(&Value::Real(81.0)), "Te hoog: 81");
    }

    #[test]
    fn discrete() {
        let a = AlarmDef {
            name: "Storing".into(),
            condition: Condition::Equals { value: true },
            priority: 1,
            message: String::new(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        assert_eq!(a.evaluate(&Value::Bool(true), false), Some(true));
        assert_eq!(a.evaluate(&Value::Int(0), false), Some(false));
    }

    #[test]
    fn real_value_is_rounded_in_message() {
        let a = AlarmDef {
            name: "HI".into(),
            condition: Condition::Above { limit: 1.0 },
            priority: 2,
            message: "hoog: {value}".into(),
            message_i18n: Default::default(),
            deadband: 0.0,
        };
        assert_eq!(a.render(&Value::Real(71.65093)), "hoog: 71.65");
        assert_eq!(a.render(&Value::Real(80.0)), "hoog: 80");
    }

    #[test]
    fn translates_a_rendered_message() {
        let mut a = AlarmDef {
            name: "HI".into(),
            condition: Condition::Above { limit: 1.0 },
            priority: 2,
            message: "High: {value} °C".into(),
            message_i18n: [("nl".to_string(), "Te hoog: {value} °C".to_string())].into(),
            deadband: 0.0,
        };
        let m = a.render(&Value::Real(71.65093));
        assert_eq!(a.translate(&m)["nl"], "Te hoog: 71.65 °C");
        assert!(a.translate("Something else").is_empty());
        a.message = "Fault".into();
        assert_eq!(a.translate("Fault").len(), 1);
        assert!(a.translate("Old text").is_empty());
    }
}
