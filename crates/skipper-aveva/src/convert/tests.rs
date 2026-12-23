use super::*;
use crate::dump::parse_text;

const UDA_V: &str = r#"<UDAInfo><Attribute Name="Open" DataType="MxBoolean" Category="MxCategoryCalculated" Security="MxSecurityReadOnly" IsArray="false" InheritedFromTagName="$Valve"/><Attribute Name="Cmd" DataType="MxBoolean" Category="MxCategoryWriteable_USC_Lockable" Security="MxSecurityOperate" IsArray="false"/><Attribute Name="Fault" DataType="MxBoolean" Category="MxCategoryCalculated" Security="MxSecurityReadOnly" IsArray="false"/><Attribute Name="Hist" DataType="MxInteger" Category="MxCategoryCalculated" Security="MxSecurityReadOnly" IsArray="true" ArrayElementCount="10"/></UDAInfo>"#;
const EXT_V: &str = r#"<ExtensionInfo><ObjectExtension/><AttributeExtension><Attribute Name="Open" ExtensionType="inputextension"/><Attribute Name="Open" ExtensionType="historyextension"/><Attribute Name="Cmd" ExtensionType="outputextension"/><Attribute Name="Fault" ExtensionType="inputextension"/><Attribute Name="Fault" ExtensionType="alarmextension"/></AttributeExtension></ExtensionInfo>"#;

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn dump() -> String {
    let mut s = String::new();
    s.push_str(":TEMPLATE=$Valve\n");
    s.push_str(":Tagname,Area,SecurityGroup,Container,ContainedName,ShortDesc,UDAs,Extensions,Open.InputSource,Cmd.OutputDest,Fault.InputSource,Fault.Priority,Fault.DescAttrName,Open.ValueDeadBand,Open.ForceStoragePeriod,Fault.ActiveAlarmState,Open.TrendHi,Close.ExecuteText,Close.TriggerType,Weird.Setting\n");
    // Regular layout: 4 bytes per valve in DB110 from byte 0, one outlier on another DB, one unconnected.
    let rows = [
        (
            "YV_110311",
            "PLC01.Fast.DB110,X0.0",
            "PLC01.Fast.DB110,X0.1",
            "PLC01.Fast.DB110,X0.2",
            "500",
        ),
        (
            "YV_110312",
            "PLC01.Fast.DB110,X4.0",
            "PLC01.Fast.DB110,X4.1",
            "PLC01.Fast.DB110,X4.2",
            "500",
        ),
        (
            "YV-110313",
            "PLC01.Fast.DB110,X8.0",
            "PLC01.Fast.DB110,X8.1",
            "PLC01.Fast.DB110,X8.2",
            "100",
        ),
        (
            "YV110314",
            "PLC02.Slow.DB7,X0.0",
            "PLC02.Slow.DB7,X0.1",
            "PLC02.Slow.MX5.0",
            "500",
        ),
        ("Valve_Spare", "---", "---", "---", "500"),
    ];
    for (name, open, cmd, fault, prio) in rows {
        let cells = [
            name.to_string(),
            "A1101".into(),
            "Default".into(),
            String::new(),
            String::new(),
            q(&format!("Valve {name}")),
            q(UDA_V),
            q(EXT_V),
            q(open),
            q(cmd),
            q(fault),
            prio.into(),
            "me.ShortDesc".into(),
            "0".into(),
            "0".into(),
            "true".into(),
            "1".into(),
            q("me.Cmd = false;\nLogMessage(\"x\");"),
            "OnTrue".into(),
            "7".into(),
        ];
        s.push_str(&cells.join(","));
        s.push('\n');
    }
    s.push_str(":TEMPLATE=$Tank\n");
    s.push_str(":Tagname,Area,Container,ShortDesc,Level.Input.InputSource,Level.EngUnits,Level.Historized,Level.ValueDeadBand,Level.Hi.Limit,Level.Hi.Alarmed,Level.Hi.Priority,Level.HiHi.Limit,Level.HiHi.Alarmed,Level.Lo.Limit,Level.Lo.Alarmed\n");
    s.push_str(
        "TK110301,A1101,,Tank 1,\"PLC01.Slow.DB20,REAL0\",%,true,0.5,80,true,300,95,true,5,false\n",
    );
    s.push_str(
        "TK110302,A1101,,Tank 2,\"PLC01.Slow.DB21,REAL0\",%,true,0.5,85,true,300,95,true,5,false\n",
    );
    s.push_str(
        "TK110303,A1101,,Tank 3,\"PLC01.Slow.DB22,REAL0\",%,true,0.5,80,true,300,95,true,5,false\n",
    );
    // A valve contained in a tank.
    s.push_str(":TEMPLATE=$Valve2\n:Tagname,Area,Container,ShortDesc,Pos.InputSource\n");
    s.push_str("YV110399,A1101,TK110301,Bottom valve,\"PLC01.Fast.DB30,INT2\"\n");
    s
}

fn conv(opts: &Options) -> Conversion {
    let d = parse_text(&dump()).unwrap_or_else(|e| panic!("{e}"));
    convert(&d, opts)
}

fn tpl<'a>(c: &'a Conversion, n: &str) -> &'a Template {
    c.templates
        .iter()
        .find(|t| t.name == n)
        .unwrap_or_else(|| panic!("no template {n}"))
}

fn inst<'a>(c: &'a Conversion, n: &str) -> &'a Instance {
    c.instances
        .iter()
        .find(|t| t.name == n)
        .unwrap_or_else(|| panic!("no instance {n}"))
}

#[test]
fn names_follow_the_plant_convention() {
    let c = conv(&Options::default());
    for n in [
        "YV110311",
        "YV110312",
        "YV110313",
        "YV110314",
        "Valve_Spare",
        "TK110301",
    ] {
        inst(&c, n);
    }
    assert!(c
        .report
        .renamed
        .iter()
        .any(|r| r.from == "YV-110313" && r.to == "YV110313"));
    // Areas are no equipment tags.
    assert_eq!(c.report.tag_convention_other, vec!["Valve_Spare"]);
    let c = conv(&Options {
        normalize_names: false,
        ..Default::default()
    });
    inst(&c, "YV_110311");
    inst(&c, "YV-110313");
}

#[test]
fn template_attributes_and_io_pattern() {
    let c = conv(&Options::default());
    let v = tpl(&c, "Valve");
    assert_eq!(v.parameters, vec!["db", "base"]);
    assert_eq!(v.level, EquipmentLevel::ControlModule);
    let a = |n: &str| {
        v.attributes
            .iter()
            .find(|a| a.name == n)
            .unwrap_or_else(|| panic!("no attr {n}"))
    };
    assert_eq!(a("Open").io.as_deref(), Some("DB{db}.DBX{base}.0"));
    assert_eq!(a("Cmd").io.as_deref(), Some("DB{db}.DBX{base}.1"));
    assert_eq!(a("Cmd").access, Access::ReadWrite);
    assert_eq!(a("Open").access, Access::Read);
    assert!(a("Open").historize);
    assert_eq!(a("Open").log_deadband, None);
    assert_eq!(a("Open").scan_group.as_deref(), Some("Fast"));
    assert_eq!(a("Fault").alarms.len(), 1);
    assert_eq!(a("Fault").alarms[0].priority, 500);
    assert_eq!(
        a("Fault").alarms[0].message,
        "",
        "reference texts are dropped"
    );
    assert!(
        v.attributes.iter().all(|a| a.name != "Hist"),
        "arrays are skipped"
    );

    let y2 = inst(&c, "YV110312");
    assert_eq!(y2.parameters["db"], "110");
    assert_eq!(y2.parameters["base"], "4");
    assert_eq!(y2.device.as_deref(), Some("PLC01"));
    assert!(y2.overrides.is_empty());
    assert_eq!(y2.parent.as_deref(), Some("A1101"));
    assert_eq!(y2.description, "Valve YV_110312");

    // Other PLC, other DB, a bit memory fault, other scan group.
    let y4 = inst(&c, "YV110314");
    assert_eq!(y4.device.as_deref(), Some("PLC02"));
    assert_eq!(y4.parameters["db"], "7");
    assert_eq!(y4.overrides["Fault"].io.as_deref(), Some("MX5.0"));
    assert_eq!(y4.overrides["Open"].scan_group.as_deref(), Some("Slow"));
    // Other alarm priority on one valve.
    let y3 = inst(&c, "YV110313");
    assert_eq!(
        y3.overrides["Fault"].alarms.as_ref().map(|a| a[0].priority),
        Some(100)
    );
    // Unconnected: I/O switched off per attribute.
    let sp = inst(&c, "Valve_Spare");
    assert_eq!(sp.overrides["Open"].io.as_deref(), Some(""));
    assert_eq!(sp.device, None);

    let r = &c.report.templates[0];
    assert!(r.io_pattern);
    assert_eq!(r.scripts.len(), 1);
    assert_eq!(r.scripts[0].name, "Close");
    assert!(r.scripts[0].text.contains("LogMessage"));
    assert_eq!(r.unmapped_columns, vec!["Weird.Setting"]);
    assert!(r.skipped_attributes.iter().any(|s| s.starts_with("Hist")));
}

#[test]
fn analog_alarms_with_per_instance_limits() {
    let c = conv(&Options::default());
    let t = tpl(&c, "Tank");
    let l = &t.attributes[0];
    assert_eq!(l.name, "Level");
    assert_eq!(l.data_type, DataType::Real);
    assert_eq!(l.unit.as_deref(), Some("%"));
    assert_eq!(l.log_deadband, Some(0.5));
    assert_eq!(l.io.as_deref(), Some("DB{db}.DBD{base}"));
    let names: Vec<&str> = l.alarms.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["HIHI", "HI"], "Lo is not alarmed");
    assert_eq!(l.alarms[1].condition, Condition::Above { limit: 80.0 });
    assert_eq!(l.alarms[1].priority, 300);
    let t2 = inst(&c, "TK110302");
    let own = t2.overrides["Level"].alarms.clone().unwrap_or_default();
    assert_eq!(own[1].condition, Condition::Above { limit: 85.0 });
    assert_eq!(t2.parameters["db"], "21");
}

#[test]
fn hierarchy_and_levels() {
    let c = conv(&Options::default());
    // A1101 is not in the dump: created as Area.
    assert_eq!(c.report.created_areas, vec!["A1101"]);
    assert_eq!(tpl(&c, AREA_TEMPLATE).level, EquipmentLevel::Area);
    assert_eq!(inst(&c, "YV110399").parent.as_deref(), Some("TK110301"));
    // Tank contains a valve: equipment module.
    assert_eq!(tpl(&c, "Tank").level, EquipmentLevel::EquipmentModule);
    assert_eq!(tpl(&c, "Valve2").attributes[0].data_type, DataType::Int);

    let mut o = Options::default();
    o.levels.insert("Tank".into(), EquipmentLevel::Unit);
    o.template_names.insert("$Valve".into(), "Klep".into());
    o.skip.insert("$Valve2".into());
    let c = conv(&o);
    assert_eq!(tpl(&c, "Tank").level, EquipmentLevel::Unit);
    assert_eq!(inst(&c, "YV110311").template, "Klep");
    assert!(c.instances.iter().all(|i| i.name != "YV110399"));
}

#[test]
fn devices_from_mapping() {
    let mut o = Options::default();
    o.devices.insert(
        "PLC01".into(),
        DeviceMap {
            name: "S7_1101".into(),
            address: Some("10.1.1.10".into()),
            rack: 0,
            slot: 2,
        },
    );
    let c = conv(&o);
    assert_eq!(inst(&c, "YV110311").device.as_deref(), Some("S7_1101"));
    assert_eq!(c.devices.len(), 1);
    let d = &c.devices[0];
    assert!(d.scan_groups.contains_key("Fast") && d.scan_groups.contains_key("Slow"));
    let di: Vec<&str> = c
        .report
        .di_objects
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(di, vec!["PLC01", "PLC02"]);
    assert_eq!(c.report.di_objects[0].device, "S7_1101");
}

#[test]
fn result_resolves_in_the_model() {
    use skipper_model::Resolver;
    let c = conv(&Options::default());
    let r = Resolver::new(&c.templates, &c.instances).unwrap_or_else(|e| panic!("{e}"));
    if let Err(e) = r.validate() {
        panic!("{e:?}");
    }
    let tags = r.all_tags().unwrap_or_else(|e| panic!("{e}"));
    let get = |n: &str| {
        tags.iter()
            .find(|t| t.name == n)
            .unwrap_or_else(|| panic!("no tag {n}"))
    };
    assert_eq!(
        get("YV110312.Open")
            .address
            .as_ref()
            .map(|a| a.to_string())
            .as_deref(),
        Some("DB110.DBX4.0")
    );
    assert_eq!(
        get("YV110314.Fault")
            .address
            .as_ref()
            .map(|a| a.to_string())
            .as_deref(),
        Some("MX5.0")
    );
    assert_eq!(
        get("TK110303.Level")
            .address
            .as_ref()
            .map(|a| a.to_string())
            .as_deref(),
        Some("DB22.DBD0:REAL")
    );
    assert!(get("Valve_Spare.Open").address.is_none());
}

#[test]
fn helpers() {
    assert_eq!(normalize_name("yv_110311"), "YV110311");
    assert_eq!(normalize_name("PU-110301"), "PU110301");
    assert_eq!(normalize_name("TIC 110301"), "TIC110301");
    assert_eq!(normalize_name("Tank 1"), "Tank_1");
    assert_eq!(normalize_name("1abc"), "X_1abc");
    assert!(is_plant_tag("YV110311") && is_plant_tag("FICA110311"));
    assert!(!is_plant_tag("Y110311") && !is_plant_tag("YV-110311") && !is_plant_tag("YV1103111"));
    assert_eq!(map_priority(1.0), 1);
    assert_eq!(map_priority(500.0), 500);
    assert_eq!(map_priority(1200.0), 999);
    assert_eq!(literal_text("me.ShortDesc"), "");
    assert_eq!(literal_text("Valve fault"), "Valve fault");
}
