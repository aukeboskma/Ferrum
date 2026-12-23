//! Operating an attribute from a screen: which right it needs, how the operator confirms,
//! and which values are allowed.
//!
//! This is the security class of an attribute. It says nothing about whether the attribute
//! can be written at all; that is [`crate::Access`]. The runtime checks both, whatever
//! screen or script a write comes from.

use serde::{Deserialize, Serialize};
use skipper_core::{DataType, Value};

/// Function of a writable attribute without its own [`Operate`].
pub const DEFAULT_FUNCTION: &str = "value.write";

/// What the operator must do before a command goes out, from light to heavy.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Confirm {
    /// Sent at once.
    #[default]
    None,
    /// Confirm in a dialog.
    Confirm,
    /// Enter the own password again (AVEVA: Secured Write).
    Password,
    /// A second person with the same right enters name and password (AVEVA: Verified Write).
    Second,
}

impl Confirm {
    pub fn as_str(self) -> &'static str {
        match self {
            Confirm::None => "none",
            Confirm::Confirm => "confirm",
            Confirm::Password => "password",
            Confirm::Second => "second",
        }
    }

    pub fn parse(s: &str) -> Option<Confirm> {
        [
            Confirm::None,
            Confirm::Confirm,
            Confirm::Password,
            Confirm::Second,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
    }
}

/// Security class of an attribute.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operate {
    /// Right a user needs, e.g. `valve.operate`. Rights are given per function on `/rights`.
    pub function: String,
    #[serde(default)]
    pub confirm: Confirm,
    /// The only values that may be written, each with its own confirmation. For command
    /// words such as those of a phase. Empty: every value of the data type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<OperateValue>,
    /// Attribute of the same object that shows the result. Its value goes into the audit
    /// trail, because a command bit itself is reset by the PLC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// One allowed value of a command attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperateValue {
    /// As text, e.g. `65536`.
    pub value: String,
    /// Name in the audit trail, e.g. `Start`.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub confirm: Confirm,
}

/// Function names: lower case letters, digits, `.`, `_` and `-`, at most 64.
pub fn valid_function(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

impl Operate {
    pub fn new(function: impl Into<String>, confirm: Confirm) -> Self {
        Self {
            function: function.into(),
            confirm,
            ..Default::default()
        }
    }

    pub fn status(mut self, attribute: impl Into<String>) -> Self {
        self.status = Some(attribute.into());
        self
    }

    pub fn value(mut self, value: impl ToString, text: &str, confirm: Confirm) -> Self {
        self.values.push(OperateValue {
            value: value.to_string(),
            text: text.into(),
            confirm,
        });
        self
    }

    /// Confirmation for `value`, and the entry of the list it matches.
    /// `Err` when only listed values are allowed and this is not one of them.
    pub fn check(
        &self,
        value: &Value,
        data_type: DataType,
    ) -> Result<(Confirm, Option<&OperateValue>), String> {
        if self.values.is_empty() {
            return Ok((self.confirm, None));
        }
        self.values
            .iter()
            .find(|v| Value::parse_as(&v.value, data_type).as_ref() == Ok(value))
            .map(|v| (self.confirm.max(v.confirm), Some(v)))
            .ok_or_else(|| format!("{value} is not an allowed command"))
    }

    /// Whether the definition itself is right, for an attribute of `data_type`.
    pub fn validate(&self, data_type: DataType) -> Result<(), String> {
        if !valid_function(&self.function) {
            return Err(format!(
                "`{}` is not a valid function name (lower case letters, digits, . _ -)",
                self.function
            ));
        }
        for v in &self.values {
            Value::parse_as(&v.value, data_type)
                .map_err(|e| format!("command `{}`: {e}", v.text))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_values_only() {
        let o = Operate::new("phase.command", Confirm::None)
            .value(65536, "Start", Confirm::Confirm)
            .value(1_048_576, "Abort", Confirm::Password);
        let check = |v| {
            o.check(&Value::DInt(v), DataType::DInt)
                .map(|(c, e)| (c, e.map(|e| e.text.clone()).unwrap_or_default()))
        };
        assert_eq!(check(65536), Ok((Confirm::Confirm, "Start".into())));
        assert_eq!(check(1_048_576), Ok((Confirm::Password, "Abort".into())));
        // Abort with an operator id in the low word must not get past the password.
        assert!(check(1_048_577).is_err());
        assert_eq!(o.validate(DataType::DInt), Ok(()));
        assert!(o.validate(DataType::Bool).is_err());
        assert!(Operate::new("Phase command", Confirm::None)
            .validate(DataType::Bool)
            .is_err());
    }

    #[test]
    fn any_value_without_a_list() {
        let o = Operate::new("valve.operate", Confirm::Confirm);
        assert_eq!(
            o.check(&Value::Bool(true), DataType::Bool),
            Ok((Confirm::Confirm, None))
        );
        assert!(Confirm::Second > Confirm::Password && Confirm::Password > Confirm::Confirm);
        assert_eq!(Confirm::parse("second"), Some(Confirm::Second));
    }
}
