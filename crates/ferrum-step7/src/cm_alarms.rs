//! Alarms of the control modules: one alarm per device, on its attribute `Storing`.
//!
//! The PLC program combines the causes (hardware fault, end position, out of range) in
//! `Fault`, so one fault gives one alarm. The cause is on the faceplate.

use ferrum_core::alarm::{AlarmDef, Condition};
use ferrum_model::Attribute;

/// Template, priority, message, message in Dutch.
const FAULTS: &[(&str, u8, &str, &str)] = &[
    ("TP_Klep", 3, "Valve fault", "Storing klep"),
    ("TP_Motor", 2, "Motor fault", "Storing motor"),
    ("TP_AI", 3, "Analog input fault", "Storing analoge ingang"),
    ("TP_AO", 3, "Analog output fault", "Storing analoge uitgang"),
    ("TP_DI", 3, "Digital input fault", "Storing digitale ingang"),
    (
        "TP_DO",
        3,
        "Digital output fault",
        "Storing digitale uitgang",
    ),
    ("TP_FQ", 4, "Totaliser fault", "Storing teller"),
];

/// `attribute` with its alarm, when it is the fault bit of `template`.
pub(crate) fn with_alarm(template: &str, attribute: Attribute) -> Attribute {
    let fault = FAULTS
        .iter()
        .find(|f| f.0 == template && attribute.name == "Storing");
    let Some((_, priority, message, nl)) = fault else {
        return attribute;
    };
    attribute.alarm(AlarmDef {
        name: "Storing".into(),
        condition: Condition::Equals { value: true },
        priority: *priority,
        message: (*message).into(),
        message_i18n: [("nl".to_string(), (*nl).to_string())].into(),
        deadband: 0.0,
    })
}
