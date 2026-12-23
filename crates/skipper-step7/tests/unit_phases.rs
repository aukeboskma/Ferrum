//! Phases, recipe and conditions of a production unit. All tags are made up.

use skipper_model::{resolve_instance, Instance, Resolver};
use skipper_step7::unit_phases::conditions::Conditions;
use skipper_step7::unit_phases::{extend, Report};
use skipper_step7::units::{convert, Conversion, Options};
use skipper_step7::{layouts, symbols, Source};

fn conversion() -> (Conversion, Report) {
    let text = include_str!("data/unit_phases.awl");
    let src = Source::parse(text).unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/unit_phases.sdf"));
    let (dbs, problems) = layouts(&src, &sym);
    assert!(problems.is_empty(), "{problems:?}");
    let opts = Options {
        device: "PLC1".into(),
        area: Some("PLC1".into()),
    };
    let mut c = convert(&dbs, &sym, &opts);
    let mut conditions = Conditions::default();
    conditions.scan(text);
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

/// Address and description of one attribute.
fn tag(c: &Conversion, name: &str, attr: &str) -> (Option<String>, String) {
    let r = Resolver::new(&c.templates, &c.instances).unwrap_or_else(|e| panic!("{e}"));
    if let Err(e) = r.validate() {
        panic!("{e:?}");
    }
    resolve_instance(&r, object(c, name))
        .unwrap_or_else(|e| panic!("{e}"))
        .into_iter()
        .find(|t| t.attribute == attr)
        .map(|t| (t.address.map(|a| a.to_string()), t.description))
        .unwrap_or_else(|| panic!("{name}.{attr}"))
}

fn address(c: &Conversion, name: &str, attr: &str) -> Option<String> {
    tag(c, name, attr).0
}

#[test]
fn units_record_their_batches() {
    let (c, _) = conversion();
    let r = Resolver::new(&c.templates, &c.instances).unwrap_or_else(|e| panic!("{e}"));
    let tags = r
        .batch_tags(object(&c, "WW200500"))
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_default();
    for (field, attr) in [
        ("batch_id", "BatchID"),
        ("step", "Prod_StepNo"),
        ("work_id", "WorkID"),
        ("recipe", "Recipe"),
    ] {
        assert!(
            tags.contains(&(field, format!("WW200500.{attr}"))),
            "{field}"
        );
    }
}

#[test]
fn a_phase_becomes_an_object_below_its_unit() {
    let (c, report) = conversion();
    assert_eq!(report.phases, 5, "{report:?}");
    let p = object(&c, "WW200500_Prod");
    assert_eq!(p.template, "TP_Fase");
    assert_eq!(p.parent.as_deref(), Some("WW200500"));
    assert_eq!(p.description, "Production");
    assert_eq!(
        p.description_i18n.get("nl").map(String::as_str),
        Some("Productie")
    );
    // A phase without a sequence has no step number.
    assert!(address(&c, "WW200500_Maint", "State").is_some());
    assert_eq!(address(&c, "WW200500_Maint", "StepNo"), None);
    // A command without status and sequence is not a phase.
    assert!(!c.instances.iter().any(|i| i.name == "WW200500_Unit"));
    // The unit itself shows the same addresses as its production phase.
    for (unit, phase) in [
        ("Prod_C", "C"),
        ("Prod_State", "State"),
        ("Prod_StepNo", "StepNo"),
    ] {
        let a = address(&c, "WW200500", unit);
        assert!(a.is_some(), "{unit}");
        assert_eq!(a, address(&c, "WW200500_Prod", phase));
    }
}

#[test]
fn a_phase_with_another_layout_gets_its_own_addresses() {
    let (c, _) = conversion();
    // ProdCream has an extra INT before its sequence: two bytes further than the others.
    let at = |n: &str, a: &str| -> u32 {
        let s = address(&c, n, a).unwrap_or_default();
        s.split(".DB")
            .nth(1)
            .and_then(|x| x[1..].split(':').next()?.parse().ok())
            .unwrap_or_else(|| panic!("{s}"))
    };
    let distance = |n: &str| at(n, "StepNo") - at(n, "C");
    assert_eq!(distance("WW200500_Prod"), distance("WW200500_Ster"));
    assert_eq!(
        distance("WW200500_ProdCream"),
        distance("WW200500_Prod") + 2
    );
}

#[test]
fn conditions_get_the_address_and_text_of_the_program() {
    let (c, _) = conversion();
    // Prod_IL follows Hiber and Ster (4 lists of 4 + 6 x 4 bytes) in DB 5503.
    let (a, text) = tag(&c, "WW200500_Prod", "IL1");
    assert_eq!(a.as_deref(), Some("DB5503.DBX116.0"));
    assert_eq!(text, "Incorrect equipment status");
    assert_eq!(tag(&c, "WW200500_Prod", "RF3").1, "Flow too low");
    assert_eq!(
        address(&c, "WW200500_Prod", "Reason").as_deref(),
        Some("DB5503.DBW142:INT")
    );
    // `NotUsed` has no text: the slot stays without address and description.
    assert!(!object(&c, "WW200500_Prod").overrides.contains_key("IL6"));
    // Texts set with L/T instead of a call; slot 2 is not set.
    assert_eq!(
        tag(&c, "WW200500_Ster", "IL3").1,
        "Flush water not available"
    );
    assert_eq!(tag(&c, "WW200500_Ster", "IL2"), (None, String::new()));
}

#[test]
fn transfers_get_their_conditions() {
    let (c, report) = conversion();
    let (a, text) = tag(&c, "TA100200_WW200500_Xfer", "IL2");
    assert_eq!(a.as_deref(), Some("DB1213.DBX8.0"));
    assert_eq!(text, "Incorrect material");
    assert_eq!(tag(&c, "WW200500_PL200100_Xfer", "RF1").1, "Valve fault");
    // Not in the program: reported, never guessed.
    assert!(report
        .without_conditions
        .contains(&"WW200500_PL200200_Xfer".to_string()));
}

#[test]
fn a_unit_with_recipes_is_a_tp_unit() {
    let (c, report) = conversion();
    assert_eq!(report.units, 1);
    assert_eq!(object(&c, "WW200500").template, "TP_Unit");
    for (attr, want) in [
        ("Recipe", "DB5504.DBW0:INT"),
        ("Material", "DB5504.DBD2:DINT"),
        ("Material2", "DB5504.DBD6:DINT"),
        ("RecipeQue", "DB5504.DBW10:INT"),
        ("Material2Que2", "DB5504.DBD26:DINT"),
        ("SourceTank", "DB5501.DBW28:INT"),
        ("DestTankQue", "DB5501.DBW34:INT"),
    ] {
        assert_eq!(
            address(&c, "WW200500", attr).as_deref(),
            Some(want),
            "{attr}"
        );
    }
    // Not in this DB: no address.
    assert_eq!(address(&c, "WW200500", "Target2"), None);
    // A line without a recipe DB stays what it was.
    assert_eq!(object(&c, "PL200100").template, "TP_Lijn");
}

#[test]
fn step_texts_for_the_phase_and_the_unit() {
    let (c, _) = conversion();
    let text = |scope: &str, n: i32| {
        c.step_texts
            .iter()
            .find(|s| s.scope == scope && s.step_no == n)
            .map(|s| s.text.as_str())
    };
    assert_eq!(text("WW200500_Prod", 125), Some("Production"));
    assert_eq!(text("WW200500", 125), Some("Production"));
    assert_eq!(text("WW200500_Ster", 10), Some("Heat up"));
    // Prod_Step125 does not end up at ProdCream, nor the other way round.
    assert_eq!(text("WW200500_ProdCream", 125), None);
    assert_eq!(text("TextID", 12), Some("Flow too low"));
    assert_eq!(text("TextID", -1), None);
}
