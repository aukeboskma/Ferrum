use ferrum_model::{resolve_instance, Resolver};
use ferrum_step7::plantmaster::{convert, Options};
use ferrum_step7::{layouts, symbols, Source};

fn conversion() -> ferrum_step7::plantmaster::Conversion {
    let src = Source::parse(include_str!("data/plantmaster.awl")).unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/plantmaster.sdf"));
    let (dbs, problems) = layouts(&src, &sym);
    assert!(problems.is_empty(), "{problems:?}");
    let opts = Options {
        device: "PLC1100".into(),
        area: Some("PLC1100".into()),
    };
    convert(&dbs, &sym, &opts)
}

fn addresses(inst: &str) -> Vec<(String, Option<String>)> {
    let c = conversion();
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
        .map(|t| (t.attribute, t.address.map(|a| a.to_string())))
        .collect()
}

fn addr(list: &[(String, Option<String>)], attr: &str) -> Option<String> {
    list.iter()
        .find(|(a, _)| a == attr)
        .and_then(|(_, x)| x.clone())
}

#[test]
fn xfer_from_tank_db_struct() {
    let c = conversion();
    // PL110200_XferOut has no FB: a spare struct, not a transfer.
    assert_eq!(c.report.xfers, 2);
    assert_eq!(
        c.report.xfers_without_fb,
        vec!["PL110200_TA111100_Xfer".to_string()]
    );
    let x = addresses("PL110100_TA111100_Xfer");
    // Struct at byte 34: C 34, PL 38, SL 40, HMI 42..45, QueIndex 46, Acquired 66.
    assert_eq!(addr(&x, "Commando").as_deref(), Some("DB1201.DBD34:DINT"));
    assert_eq!(addr(&x, "Status").as_deref(), Some("DB1201.DBW38:INT"));
    assert_eq!(addr(&x, "Actief").as_deref(), Some("DB1201.DBX38.2"));
    assert_eq!(addr(&x, "Gevraagd").as_deref(), Some("DB1201.DBX40.1"));
    assert_eq!(addr(&x, "Interlock").as_deref(), Some("DB1201.DBX45.0"));
    assert_eq!(addr(&x, "Volgorde").as_deref(), Some("DB1201.DBW46:INT"));
    assert_eq!(addr(&x, "Acquired").as_deref(), Some("DB1201.DBD66:DINT"));
}

#[test]
fn tank_unit_and_phase() {
    let t = addresses("TA111100");
    assert_eq!(addr(&t, "WorkID").as_deref(), Some("DB1201.DBD4:DINT"));
    assert_eq!(addr(&t, "BatchID").as_deref(), Some("DB1201.DBD8:DINT"));
    assert_eq!(addr(&t, "Fill_C").as_deref(), Some("DB1201.DBD18:DINT"));
    assert_eq!(addr(&t, "Fill_State").as_deref(), Some("DB1201.DBW22:INT"));
    assert_eq!(addr(&t, "Fill_IL").as_deref(), Some("DB1201.DBX27.0"));
    assert_eq!(addr(&t, "Fill_StepNo").as_deref(), Some("DB1201.DBW30:INT"));
    // Unit timers after the two transfer structs (34 + 2 * 60).
    assert_eq!(
        addr(&t, "RemainTimeCleaned").as_deref(),
        Some("DB1201.DBD154:REAL")
    );
    assert_eq!(
        addr(&t, "ActualProductTime").as_deref(),
        Some("DB1201.DBD158:DINT")
    );
    // No empty or agitate phase in this DB: disconnected.
    assert_eq!(addr(&t, "Empt_State"), None);
    assert_eq!(addr(&t, "Agit_C"), None);
}

#[test]
fn deviating_layout_gets_overrides() {
    let c = conversion();
    assert!(
        c.report.overridden.contains(&"LP110101".to_string()),
        "{:?}",
        c.report
    );
    let lp = addresses("LP110101");
    assert_eq!(addr(&lp, "MaterialID").as_deref(), Some("DB1001.DBD8:DINT"));
    assert_eq!(
        addr(&lp, "Empt_StepNo").as_deref(),
        Some("DB1001.DBW24:INT")
    );
    assert_eq!(addr(&lp, "WorkID"), None);
}

#[test]
fn line_without_layout_has_no_addresses() {
    let c = conversion();
    // PL110100 and PL123100 have no DB in the source; WW123500 has.
    assert_eq!((c.report.lines, c.report.lines_with_layout), (3, 1));
    assert!(addresses("PL110100").iter().all(|(_, a)| a.is_none()));
}

#[test]
fn xfer_in_a_unit_that_is_not_a_tank() {
    // "WW123500".PL123100_XferIn: the WW unit holds the status of its transfer to
    // PL123100, so both become lines and the transfer hangs under the WW unit.
    let c = conversion();
    let x = c
        .instances
        .iter()
        .find(|i| i.name == "WW123500_PL123100_Xfer")
        .unwrap_or_else(|| panic!("{:?}", c.report));
    assert_eq!(x.parent.as_deref(), Some("WW123500"));
    for l in ["WW123500", "PL123100"] {
        assert!(
            c.instances
                .iter()
                .any(|i| i.name == l && i.template == "TP_Lijn"),
            "{l}"
        );
    }
    let a = addresses("WW123500_PL123100_Xfer");
    assert_eq!(addr(&a, "Commando").as_deref(), Some("DB5501.DBD8:DINT"));
    assert_eq!(addr(&a, "Status").as_deref(), Some("DB5501.DBW12:INT"));
    let w = addresses("WW123500");
    assert_eq!(addr(&w, "WorkID").as_deref(), Some("DB5501.DBD4:DINT"));
}
