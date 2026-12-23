//! Alarms of the control modules: one alarm per device, on its attribute `Storing`.
//!
//! The PLC program combines the causes (hardware fault, end position, out of range) in
//! `Fault`, so one fault gives one alarm. The cause is on the faceplate.

use skipper_core::alarm::{AlarmDef, Condition};
use skipper_model::Attribute;

/// Template, priority, message, message in Dutch.
const FAULTS: &[(&str, u16, &str, &str)] = &[
    ("TP_Klep", 600, "Valve fault", "Storing klep"),
    ("TP_Motor", 300, "Motor fault", "Storing motor"),
    ("TP_AI", 600, "Analog input fault", "Storing analoge ingang"),
    (
        "TP_AO",
        600,
        "Analog output fault",
        "Storing analoge uitgang",
    ),
    (
        "TP_DI",
        600,
        "Digital input fault",
        "Storing digitale ingang",
    ),
    (
        "TP_DO",
        600,
        "Digital output fault",
        "Storing digitale uitgang",
    ),
    ("TP_FQ", 900, "Totaliser fault", "Storing teller"),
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
