use skipper_model::{resolve_instance, Resolver};
use skipper_step7::control_modules::{convert, Conversion};
use skipper_step7::units::Options;
use skipper_step7::{layouts, symbols, Source};

fn conversion() -> Conversion {
    let src =
        Source::parse(include_str!("data/control_modules.awl")).unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/control_modules.sdf"));
    let (dbs, problems) = layouts(&src, &sym);
    assert!(problems.is_empty(), "{problems:?}");
    let opts = Options {
        device: "PLC1".into(),
        area: None,
    };
    convert(&dbs, &opts)
}

fn addresses(c: &Conversion, inst: &str) -> Vec<(String, String, bool)> {
    let r = Resolver::new(&c.templates, &c.instances).unwrap_or_else(|e| panic!("{e}"));
    if let Err(e) = r.validate() {
        panic!("{e:?}");
    }
    let i = c
        .instances
        .iter()
        .find(|i| i.name == inst)
        .unwrap_or_else(|| panic!("{inst}"));
    resolve_instance(&r, i)
        .unwrap_or_else(|e| panic!("{e}"))
        .into_iter()
        .map(|t| {
            let a = t.address.map(|a| a.to_string()).unwrap_or_default();
            (t.attribute, a, t.access != skipper_model::Access::Read)
        })
        .collect()
}

fn addr(list: &[(String, String, bool)], attr: &str) -> String {
    list.iter()
        .find(|(a, ..)| a == attr)
        .map(|(_, x, _)| x.clone())
        .unwrap_or_else(|| panic!("{attr}"))
}

#[test]
fn valves_from_the_status_db() {
    let c = conversion();
    let valves: Vec<&str> = c
        .instances
        .iter()
        .filter(|i| i.template == "TP_Klep")
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(valves, ["PV300621", "PV300622"]);
    // Spare1 sits between them: the second valve starts at byte 8.
    let a = addresses(&c, "PV300622");
    assert_eq!(addr(&a, "Storing"), "DB402.DBX8.6");
    assert_eq!(addr(&a, "IsOpen"), "DB402.DBX11.6");
    assert_eq!(addr(&a, "IsDicht"), "DB402.DBX11.7");
    assert_eq!(addr(&a, "Open"), "DB402.DBX11.3");
    assert_eq!(addr(&a, "Hand"), "DB402.DBX11.2");
    // PV300622 is not in the command DB: nothing to operate.
    assert_eq!(addr(&a, "ManMode"), "");
    let i = c
        .instances
        .iter()
        .find(|i| i.name == "PV300621")
        .expect("present");
    assert_eq!(i.parent, None);
    assert_eq!(i.device.as_deref(), Some("PLC1"));
}

#[test]
fn valve_commands_from_the_command_db() {
    let c = conversion();
    let a = addresses(&c, "PV300621");
    assert_eq!(addr(&a, "ManMode"), "DB401.DBX3.2");
    assert_eq!(addr(&a, "ManMain1"), "DB401.DBX3.3");
    assert_eq!(addr(&a, "AlarmReset"), "DB401.DBX3.6");
    let t = c
        .templates
        .iter()
        .find(|t| t.name == "TP_Klep")
        .expect("present");
    // The status is read-only, a command works in a simulation only: nothing here may
    // be writable on the real PLC.
    for a in &t.attributes {
        let command = a.io.as_deref().is_some_and(|io| io.contains("{cdb}"));
        let want = if command {
            skipper_model::Access::Simulation
        } else {
            skipper_model::Access::Read
        };
        assert_eq!(a.access, want, "{}", a.name);
        assert_eq!(a.operate.is_some(), command, "{}", a.name);
    }
}

#[test]
fn analog_values() {
    let c = conversion();
    let a = addresses(&c, "PT300102");
    assert_eq!(addr(&a, "PV"), "DB452.DBD16:REAL");
    assert_eq!(addr(&a, "AutoEUValue"), "DB452.DBD20:REAL");
    assert_eq!(addr(&a, "OutOfRange"), "DB452.DBX12.2");
}

#[test]
fn report_per_kind() {
    let c = conversion();
    let valve = c
        .report
        .iter()
        .find(|k| k.template == "TP_Klep")
        .expect("present");
    assert_eq!(valve.objects, 2);
    assert_eq!(valve.spares, ["Spare1"]);
    let motor = c
        .report
        .iter()
        .find(|k| k.template == "TP_Motor")
        .expect("present");
    assert!(motor.db_missing);
    assert_eq!(c.templates.len(), 2);
}

#[test]
fn objects_go_under_the_area() {
    let src =
        Source::parse(include_str!("data/control_modules.awl")).unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/control_modules.sdf"));
    let (dbs, _) = layouts(&src, &sym);
    let opts = Options {
        device: "PLC1".into(),
        area: Some("PLC1".into()),
    };
    let c = convert(&dbs, &opts);
    assert!(c
        .instances
        .iter()
        .all(|i| i.parent.as_deref() == Some("PLC1")));
}

#[test]
fn a_tag_in_two_kinds_gets_a_suffix() {
    let src =
        Source::parse(&include_str!("data/control_modules.awl").replace("PT300102", "PV300621"))
            .unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/control_modules.sdf"));
    let (dbs, _) = layouts(&src, &sym);
    let opts = Options {
        device: "PLC1".into(),
        area: None,
    };
    let c = convert(&dbs, &opts);
    assert!(c
        .instances
        .iter()
        .any(|i| i.name == "PV300621_AI" && i.template == "TP_AI"));
    let ai = c
        .report
        .iter()
        .find(|k| k.template == "TP_AI")
        .expect("present");
    assert_eq!(ai.renamed, ["PV300621_AI"]);
    assert_eq!(c.object_name("AI_S", "pv300621"), Some("PV300621_AI"));
    assert_eq!(c.object_name("Valve_S", "PV300621"), Some("PV300621"));
    assert_eq!(c.object_name("Valve_S", "PV999999"), None);
}

#[test]
fn a_fault_is_one_alarm() {
    let c = conversion();
    for t in &c.templates {
        let alarms: Vec<&str> = t
            .attributes
            .iter()
            .filter(|a| !a.alarms.is_empty())
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(alarms, ["Storing"], "{}", t.name);
    }
    let valve = c.templates.iter().find(|t| t.name == "TP_Klep");
    let fault = valve.and_then(|t| t.attributes.iter().find(|a| a.name == "Storing"));
    let alarm = &fault.expect("present").alarms[0];
    assert_eq!(alarm.message, "Valve fault");
    assert_eq!(alarm.message_i18n["nl"], "Storing klep");
}
