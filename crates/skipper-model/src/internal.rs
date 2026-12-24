//! Internal attributes: a value that Skipper keeps itself, without a PLC address.
//!
//! For what a script works out or an operator enters. The value is logged, shown, alarmed and
//! written like any other, and is still there after a restart or a switch-over. An attribute
//! that is read only for operators can be written by scripts.
//!
//! The tag lives on the server of its object, so [`crate::placement`] treats it like a tag
//! without a PLC.

use crate::object::{Attribute, AttributeOverride};
use serde::{Deserialize, Serialize};
use skipper_core::{DataType, Value};

/// "PLC" of the internal tags. No real one can be called this, see
/// [`crate::resolve::valid_name`]. The runtime adds the node: [`device_on`].
pub const DEVICE: &str = "@internal";

/// The internal tags of one node, as every server calls them.
pub fn device_on(node: &str) -> String {
    format!("{DEVICE}:{node}")
}

/// The node in a name made by [`device_on`].
pub fn node_of(device: &str) -> Option<&str> {
    device.strip_prefix(DEVICE)?.strip_prefix(':')
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Internal {
    /// Value until something is written, as text. Empty: zero, false or no text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub initial: String,
}

impl Internal {
    pub fn new(initial: impl Into<String>) -> Self {
        Internal {
            initial: initial.into(),
        }
    }

    /// `None`: nothing was given, and the type has no natural zero.
    pub fn value(&self, t: DataType) -> Result<Option<Value>, String> {
        let given = self.initial.trim();
        let text = match (given, t) {
            ("", DataType::Date | DataType::DateTime | DataType::Char) => return Ok(None),
            ("", DataType::String(_)) => "",
            ("", _) => "0",
            _ => given,
        };
        Value::parse_as(text, t)
            .map(Some)
            .map_err(|e| format!("initial value: {e}"))
    }

    /// What counts for one object. An address or formula of its own replaces the template's
    /// internal value, and the other way round.
    pub(crate) fn of(a: &Attribute, o: Option<&AttributeOverride>) -> Option<Internal> {
        match o {
            Some(o) if o.internal.is_some() => o.internal.clone(),
            Some(o) if o.io.is_some() || o.calc.is_some() => None,
            _ => a.internal.clone(),
        }
    }

    pub(crate) fn check(&self, a: &Attribute, has_source: bool) -> Result<(), String> {
        if has_source {
            return Err("is internal, but has a PLC address or a formula as well".into());
        }
        if a.parameter {
            return Err("is internal: only settings in a PLC are backed up as a parameter".into());
        }
        self.value(a.data_type).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::Placement;
    use crate::resolve::tests::{library, plant};
    use crate::{resolve_instance, Resolver};

    #[test]
    fn initial_values() {
        let v = |s: &str, t| Internal::new(s).value(t);
        assert_eq!(v("", DataType::Real), Ok(Some(Value::Real(0.0))));
        assert_eq!(v("", DataType::Bool), Ok(Some(Value::Bool(false))));
        assert_eq!(v("", DataType::Date), Ok(None));
        assert_eq!(v("12", DataType::Int), Ok(Some(Value::Int(12))));
        assert!(v("x", DataType::Int).is_err());
        assert_eq!(node_of(&device_on("plc-1")), Some("plc-1"));
        assert_eq!(node_of("PLC1"), None);
    }

    #[test]
    fn a_tag_without_a_plc_that_goes_with_its_object() {
        let (mut t, mut i) = (library(), plant());
        let mut a = Attribute::new("Total", DataType::DInt);
        a.internal = Some(Internal::new("5"));
        t[1].attributes.push(a);
        let tag = |t: &[crate::Template], i: &[crate::Instance]| {
            let r = Resolver::new(t, i).unwrap_or_else(|e| panic!("{e}"));
            r.validate().map_err(|e| e[0].to_string())?;
            let tags = resolve_instance(&r, &i[1]).map_err(|e| e.to_string())?;
            tags.into_iter()
                .find(|t| t.attribute == "Total")
                .ok_or("no tag".to_string())
        };
        let total = tag(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(total.device.as_deref(), Some(DEVICE));
        assert!(total.address.is_none());
        let p = Placement {
            default_node: "main".into(),
            devices: [("PLC1".to_string(), "plc-1".to_string())].into(),
            scripts: None,
        };
        let homes = [("Tank1", "plc-1")].into();
        assert_eq!(p.node_of(&total, &homes), "plc-1");

        // An object with an address of its own, and one with another initial value.
        let own = |io: Option<&str>, internal: Option<Internal>| AttributeOverride {
            io: io.map(str::to_string),
            internal,
            ..Default::default()
        };
        i[1].overrides
            .insert("Total".into(), own(Some("DB1.DBD0"), None));
        let connected = tag(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert!(connected.internal.is_none() && connected.address.is_some());
        i[1].overrides
            .insert("Total".into(), own(None, Some(Internal::new("9"))));
        let other = tag(&t, &i).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(other.internal, Some(Internal::new("9")));

        i[1].overrides.clear();
        t[1].attributes[1].io = Some("DB1.DBD0".into());
        assert!(tag(&t, &i).is_err_and(|e| e.contains("as well")));
        t[1].attributes[1].io = None;
        t[1].attributes[1].internal = Some(Internal::new("many"));
        assert!(tag(&t, &i).is_err_and(|e| e.contains("initial value")));
    }
}
