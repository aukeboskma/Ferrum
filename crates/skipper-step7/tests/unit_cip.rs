//! CIP circuits of a unit, which are in the DB of the CIP station. All tags are made up.

use skipper_model::{resolve_instance, Access, Instance, ResolvedTag, Resolver};
use skipper_step7::unit_phases::conditions::Conditions;
use skipper_step7::unit_phases::{extend, Report};
use skipper_step7::units::{convert, Conversion, Options};
use skipper_step7::{layouts, symbols, Source};

fn conversion() -> (Conversion, Report) {
    // Two files, as a real export: the circuits are in another one than the units.
    let texts = [
        include_str!("data/unit_phases.awl"),
        include_str!("data/unit_cip.awl"),
    ];
    let mut src = Source::default();
    let mut conditions = Conditions::default();
    for t in texts {
        src.add(t).unwrap_or_else(|e| panic!("{e}"));
        conditions.scan(t);
    }
    let sym = symbols::parse(include_str!("data/unit_phases.sdf"));
    let (dbs, problems) = layouts(&src, &sym);
    assert!(problems.is_empty(), "{problems:?}");
    let opts = Options {
        device: "PLC1".into(),
        area: Some("PLC1".into()),
    };
    let mut c = convert(&dbs, &sym, &opts);
    let (report, steps) = extend(&mut c, &dbs, &conditions, &opts);
    c.step_texts = steps;
    (c, report)
}

fn object<'a>(c: &'a Conversion, name: &str) -> &'a Instance {
    c.instances
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("{name}"))
}

fn tag(c: &Conversion, name: &str, attr: &str) -> ResolvedTag {
    let r = Resolver::new(&c.templates, &c.instances).unwrap_or_else(|e| panic!("{e}"));
    if let Err(e) = r.validate() {
        panic!("{e:?}");
    }
    resolve_instance(&r, object(c, name))
        .unwrap_or_else(|e| panic!("{e}"))
        .into_iter()
        .find(|t| t.attribute == attr)
        .unwrap_or_else(|| panic!("{name}.{attr}"))
}

fn address(c: &Conversion, name: &str, attr: &str) -> Option<String> {
    tag(c, name, attr).address.map(|a| a.to_string())
}

#[test]
fn a_circuit_belongs_to_the_unit_it_cleans() {
    let (c, report) = conversion();
    // CC04 cleans a tank: that is not a unit.
    assert_eq!(report.cip, 3, "{report:?}");
    let i = object(&c, "WW200500_CIP");
    assert_eq!(i.template, "TP_CIP");
    assert_eq!(i.parent.as_deref(), Some("WW200500"));
    assert_eq!(i.description, "CIP (CL200100 CC03)");
    assert_eq!(
        object(&c, "PL200100_CIP").description,
        "CIP (CL200100 CC01)"
    );
    // The second circuit of the same unit.
    assert_eq!(
        object(&c, "WW200500_CIP2").description,
        "CIP (CL200100 CC05)"
    );
    let t = c.templates.iter().find(|t| t.name == "TP_CIP");
    assert_eq!(t.and_then(|t| t.parent.as_deref()), Some("TP_Fase"));
}

#[test]
fn addresses_are_those_of_the_circuit_in_the_station_db() {
    let (c, _) = conversion();
    // 14 bytes of the station and 32 of CC01, so CC03 starts at 46.
    for (attr, want) in [
        ("C", "DB6001.DBD46:DINT"),
        ("State", "DB6001.DBW50:INT"),
        ("Queued", "DB6001.DBX52.1"),
        ("Selected", "DB6001.DBX52.2"),
        ("IL", "DB6001.DBX57.0"),
        ("StepNo", "DB6001.DBW58:INT"),
        ("Program", "DB6001.DBW62:INT"),
        ("Programs", "DB6001.DBW68:INT"),
        ("RemTime", "DB6001.DBW76:INT"),
        ("ProgramClean", "DB6001.DBW78:INT"),
        ("Activity", "DB6001.DBW4:INT"),
        ("TempSP", "DB6001.DBD10:REAL"),
    ] {
        let got = address(&c, "WW200500_CIP", attr);
        assert_eq!(got.as_deref(), Some(want), "{attr}");
    }
    // What the station does is the same for every circuit; not every circuit has all data.
    assert_eq!(
        address(&c, "PL200100_CIP", "Activity").as_deref(),
        Some("DB6001.DBW4:INT")
    );
    assert_eq!(address(&c, "PL200100_CIP", "ProgramClean"), None);
}

#[test]
fn conditions_of_a_circuit() {
    let (c, report) = conversion();
    let t = tag(&c, "WW200500_CIP", "IL5");
    assert_eq!(t.description, "No valid cleaning program selected");
    assert!(t.address.is_some());
    assert_eq!(tag(&c, "WW200500_CIP", "RF1").description, "Valve fault");
    assert!(address(&c, "WW200500_CIP", "Reason").is_some());
    assert!(!report.without_conditions.iter().any(|n| n.contains("_CIP")));
}

#[test]
fn machines_that_are_cleaned_with_the_unit() {
    let (c, _) = conversion();
    assert_eq!(tag(&c, "WW200500_CIP", "With1").description, "MX200600");
    assert_eq!(tag(&c, "WW200500_CIP", "With2").description, "MX200700");
    assert!(address(&c, "WW200500_CIP", "With2_En").is_some());
    assert_eq!(address(&c, "PL200100_CIP", "With1"), None);
    let t = c.templates.iter().find(|t| t.name == "TP_CIP");
    assert!(!t.is_some_and(|t| t.attributes.iter().any(|a| a.name == "With3")));
}

#[test]
fn only_a_simulation_can_be_written() {
    let (c, _) = conversion();
    let t = c.templates.iter().find(|t| t.name == "TP_CIP");
    let mut writable: Vec<&str> = Vec::new();
    for a in t.iter().flat_map(|t| &t.attributes) {
        match a.access {
            Access::Read => {}
            Access::Simulation => writable.push(&a.name),
            _ => panic!("{} can be written", a.name),
        }
    }
    writable.sort_unstable();
    assert_eq!(writable, ["C", "Program", "With1", "With2"]);
}

#[test]
fn texts_of_steps_and_programs() {
    let (c, _) = conversion();
    let text = |scope: &str, n: i32| {
        c.step_texts
            .iter()
            .find(|s| s.scope == scope && s.step_no == n)
            .map(|s| s.text.as_str())
    };
    assert_eq!(text("WW200500_CIP", 30), Some("Cleaning step"));
    assert_eq!(text("PL200100_CIP", 60), Some("Drain step 1"));
    assert_eq!(text("CipStationStep", 10), Some("Circulation"));
    assert_eq!(text("CipStationStep", 2), None);
    assert_eq!(text("CipProgram", 3), Some("Lye"));
    assert_eq!(text("CipProgram", 4), Some("Acid"));
    assert_eq!(text("CipProgram", 7), Some("LyeAcid"));
}
