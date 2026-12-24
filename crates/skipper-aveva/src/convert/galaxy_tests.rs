//! The layout of a real Galaxy dump, with made-up names: UTF-16 with BOM and CRLF, a
//! comment line, column names with their type (`Level(MxFloat)`), empty UDA and
//! extension definitions, a unit and its contained objects (`$Kettle.Clean`) in two
//! separate files, discrete alarms with an acknowledge write-back, two-digit bit
//! numbers, two DBs per object, decimal commas and step texts in a string array.

use super::*;
use crate::dump::parse_many;

fn utf16(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in text.replace('\n', "\r\n").encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

const FIXED: &str = "Tagname,Area,SecurityGroup,Container,ContainedName,AliasName,IODevice,ShortDesc,ExecutionRelativeOrder,ExecutionRelatedObject,UDAs(MxBigString),Extensions(MxBigString),CmdData(MxBigString),UserAttrData(MxBigString)";
const EMPTY_DEFS: &str = r#""<UDAInfo></UDAInfo>","<ExtensionInfo><ObjectExtension/><AttributeExtension/></ExtensionInfo>","","""#;

fn unit_file() -> Vec<u8> {
    let script_ext = r#""<ExtensionInfo><ObjectExtension><Extension Name=""Init"" ExtensionType=""ScriptExtension"" InheritedFromTagName=""$KettleBase""/></ObjectExtension><AttributeExtension/></ExtensionInfo>""#;
    let text = format!(
        "; Created on: 1-1-2030 from Galaxy: Demo\n\
         :TEMPLATE=$Kettle\n\
         :{FIXED},Level(MxFloat),Level.InputSource(MxReferenceType),Level.EngUnits(MxString),Level.ValueDeadBand(MxDouble),Fault(MxBoolean),Fault.InputSource(MxReferenceType),Fault.Priority(MxInteger),Fault.Category(MxString),Fault.ActiveAlarmState(MxBoolean),Fault.Acked.OutputDest(MxReferenceType),Fault.DiffOutputDest(MxBoolean),Init.TriggerPeriod(MxElapsedTime),Init.ExecuteTimeout.Limit(MxInteger)\n\
         KT100100,Hall1,Default,,,,PLC9.Fast,Kettle one,0,,\"<UDAInfo></UDAInfo>\",{script_ext},,,\"43,4\",\"PLC9.Fast.DB800,REAL10\",m,\"0,5\",false,\"PLC9.Fast.DB800,X14.03\",250,Discrete,false,\"PLC9.Fast.DB800,X14.04\",false,00:00:01.0000000,1000\n"
    );
    utf16(&text)
}

fn contained_file() -> Vec<u8> {
    let cols = "State(MxInteger),State.InputSource(MxReferenceType),Il(MxInteger),Il.InputSource(MxReferenceType),StepNum_Steps(MxString[])";
    let mut text = String::from("; Created on: 1-1-2030 from Galaxy: Demo\n");
    let sections = [
        (
            "$Kettle.Clean",
            "Clean",
            "PLC9.Fast",
            810,
            0,
            811,
            20,
            ",,Rinse,,Drain",
        ),
        (
            "$Kettle.AA100100xferIn",
            "AA100100xferIn",
            "PLC9.Fast",
            820,
            0,
            821,
            2,
            "",
        ),
        (
            "$Kettle.BB200100xferOut",
            "BB200100xferOut",
            "PLC7.Slow",
            30,
            40,
            31,
            42,
            "",
        ),
    ];
    for (tpl, contained, plc, db, base, db2, base2, steps) in sections {
        // The phase has one attribute more than the transfers.
        let (extra_col, extra) = if contained == "Clean" {
            (",Hold(MxBoolean)", ",false")
        } else {
            ("", "")
        };
        text.push_str(&format!(":TEMPLATE={tpl}\n:{FIXED},{cols}{extra_col}\n"));
        text.push_str(&format!(
            "KT100100_{contained},Hall1,Default,KT100100,{contained},,{plc},,0,,{EMPTY_DEFS},0,\"{plc}.DB{db},INT{base}\",0,\"{plc}.DB{db2},INT{base2}\",\"{steps}\"{extra}\n"
        ));
    }
    utf16(&text)
}

fn conv() -> Conversion {
    let (a, b) = (unit_file(), contained_file());
    let dump = parse_many(&[&a, &b]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dump.sections.len(), 4);
    convert(&dump, &Options::default())
}

fn tpl<'a>(c: &'a Conversion, n: &str) -> &'a Template {
    c.templates
        .iter()
        .find(|t| t.name == n)
        .unwrap_or_else(|| panic!("template {n}"))
}

fn inst<'a>(c: &'a Conversion, n: &str) -> &'a Instance {
    c.instances
        .iter()
        .find(|i| i.name == n)
        .unwrap_or_else(|| panic!("instance {n}"))
}

#[test]
fn typed_columns_become_attributes() {
    let c = conv();
    let k = tpl(&c, "Kettle");
    let level = k
        .attributes
        .iter()
        .find(|a| a.name == "Level")
        .expect("Level");
    assert_eq!(level.data_type, DataType::Real);
    assert_eq!(level.unit.as_deref(), Some("m"));
    assert!(level.historize, "a history setting means historised");
    let fault = k
        .attributes
        .iter()
        .find(|a| a.name == "Fault")
        .expect("Fault");
    assert_eq!(fault.data_type, DataType::Bool);
    assert_eq!(
        fault.alarms.len(),
        1,
        "discrete alarm without an Alarmed column"
    );
    let names: Vec<&str> = k.attributes.iter().map(|a| a.name.as_str()).collect();
    assert!(
        !names.contains(&"Init"),
        "a script is no attribute: {names:?}"
    );
    // Two-digit bit number `X14.03` is bit 3.
    let i = inst(&c, "KT100100");
    let base: u32 = i.parameters["base"].parse().unwrap_or(0);
    let io = fault.io.as_deref().unwrap_or("");
    assert!(io.contains("DBX") && io.ends_with(".3"), "{io}");
    assert_eq!(base, 10);
    assert_eq!(i.device.as_deref(), Some("PLC9"));

    let r = &c.report;
    let tr = r
        .templates
        .iter()
        .find(|t| t.skipper == "Kettle")
        .expect("report");
    assert_eq!(tr.scripts_without_code, vec!["Init".to_string()]);
    assert!(
        tr.notes.iter().any(|n| n.contains("Acked.OutputDest")),
        "{:?}",
        tr.notes
    );
    for t in &r.templates {
        assert!(
            t.unmapped_columns.is_empty(),
            "{}: {:?}",
            t.aveva,
            t.unmapped_columns
        );
    }
}

#[test]
fn contained_objects_and_two_dbs() {
    let c = conv();
    let clean = inst(&c, "KT100100_Clean");
    assert_eq!(clean.template, "Kettle_Clean");
    assert_eq!(clean.parent.as_deref(), Some("KT100100"));
    assert_eq!(clean.parameters["db"], "810");
    assert_eq!(clean.parameters["db2"], "811");
    assert_eq!(clean.parameters["base2"], "20");
    let t = tpl(&c, "Kettle_Clean");
    let il = t.attributes.iter().find(|a| a.name == "Il").expect("Il");
    assert_eq!(il.io.as_deref(), Some("DB{db2}.DBW{base2}"));
    assert_eq!(
        inst(&c, "KT100100_BB200100xferOut").device.as_deref(),
        Some("PLC7")
    );

    let r = &c.report;
    assert_eq!(r.contained, 3);
    assert_eq!(r.tag_convention_ok, 1);
    assert_eq!(r.tag_convention_other_count, 0);
    assert!(r.missing_containers.is_empty());
    let m = r
        .merge_suggestions
        .iter()
        .find(|m| m.templates.len() == 2)
        .expect("merge suggestion for the transfers");
    assert_eq!(m.name, "Kettle_xfer");
}

#[test]
fn step_texts_from_string_arrays() {
    let c = conv();
    let texts: Vec<(i32, &str)> = c
        .report
        .step_texts
        .iter()
        .filter(|t| t.scope == "Kettle_Clean")
        .map(|t| (t.step_no, t.text.as_str()))
        .collect();
    assert_eq!(texts, vec![(2, "Rinse"), (4, "Drain")]);
    let t = tpl(&c, "Kettle_Clean");
    assert!(t.attributes.iter().all(|a| a.name != "StepNum_Steps"));
}

#[test]
fn merging_by_template_names() {
    let (a, b) = (unit_file(), contained_file());
    let dump = parse_many(&[&a, &b]).unwrap_or_else(|e| panic!("{e}"));
    let mut opts = Options::default();
    for t in ["$Kettle.AA100100xferIn", "$Kettle.BB200100xferOut"] {
        opts.template_names.insert(t.into(), "Kettle_xfer".into());
    }
    let c = convert(&dump, &opts);
    let t = tpl(&c, "Kettle_xfer");
    assert!(t.attributes.iter().any(|a| a.name == "State"));
    assert_eq!(inst(&c, "KT100100_AA100100xferIn").template, "Kettle_xfer");
    assert_eq!(inst(&c, "KT100100_BB200100xferOut").template, "Kettle_xfer");
    assert_eq!(
        inst(&c, "KT100100_BB200100xferOut").parameters["base"],
        "40"
    );
}

/// A control module as the plant library builds them: command word, status word and
/// parameters in three DBs, named by address strings the scripts use; status bits read as
/// `me.Status.03`.
fn control_module_file() -> Vec<u8> {
    let text = format!(
        "; Created on: 1-1-2030 from Galaxy: Demo\n\
         :TEMPLATE=$CM_Valve\n\
         :{FIXED},IOAdr_Control(MxString),IOAdr_Parameter(MxString),IOAdr_Status(MxString),Control(MxInteger),Control.InputSource(MxReferenceType),Control.OutputDest(MxReferenceType),Status(MxInteger),Status.InputSource(MxReferenceType),Active(MxBoolean),Active.InputSource(MxReferenceType),Active.ValueDeadBand(MxFloat),Config(MxInteger),Config.InputSource(MxReferenceType),Delay(MxInteger),Delay.InputSource(MxReferenceType),EUValue(MxFloat),EUValue.InputSource(MxReferenceType),EUValue.TrendHi.InputSource(MxReferenceType),EUValue.TrendHi.Deadband(MxDouble),MaxEU(MxFloat),MaxEU.InputSource(MxReferenceType),Symbol(MxBoolean[]),Alm_Faulted(MxBoolean),Alm_Faulted.Priority(MxInteger),Alm_Faulted.Category(MxQualifiedEnum),Alm_Faulted.ActiveAlarmState(MxBoolean)\n"
    );
    let mut text = text;
    for (tag, n) in [("PV100101", 0u32), ("PV100102", 1)] {
        let (c, st, p) = (20 + 2 * n, 40 + 4 * n, 60 + 16 * n);
        text.push_str(&format!(
            "{tag},Hall1,Default,,,,PLC1.Slow,,0,,{EMPTY_DEFS},\
             \"PLC1.Slow.DB11,DINT{c}\",\"PLC1.Slow.DB13,DINT{p}\",\"PLC1.Slow.DB12,DINT{st}\",\
             0,\"PLC1.Slow.DB11,INT{c}\",---,\
             0,\"PLC1.Slow.DB12,DINT{st}\",\
             false,me.Status.03,\"0,0\",\
             0,\"PLC1.Slow.DB13,DINT{p}\",\
             0,\"PLC1.Slow.DB13,INT{}\",\
             0,\"PLC1.Slow.DB12,REAL{}\",me.MaxEU,\"0,0\",\
             0,\"PLC1.Slow.DB13,REAL{}\",\
             \"false,false\",false,250,Discrete,true\n",
            p + 4,
            st + 4,
            p + 8
        ));
    }
    utf16(&text)
}

#[test]
fn control_module_bits_and_script_areas() {
    let f = control_module_file();
    let dump = parse_many(&[&f]).unwrap_or_else(|e| panic!("{e}"));
    let c = convert(&dump, &Options::default());
    let t = tpl(&c, "CM_Valve");
    let attr = |n: &str| {
        t.attributes
            .iter()
            .find(|a| a.name == n)
            .unwrap_or_else(|| panic!("attribute {n}"))
    };
    // Bit 3 of the DINT at DBD{base}: the least significant byte comes last.
    let active = attr("Active");
    assert_eq!(active.data_type, DataType::Bool);
    let status_io = attr("Status").io.clone().unwrap_or_default();
    let (db_param, base_param) = status_io
        .trim_start_matches("DB{")
        .split_once("}.DBD{")
        .map(|(d, b)| (d.to_string(), b.trim_end_matches('}').to_string()))
        .unwrap_or_default();
    assert_eq!(
        active.io.as_deref(),
        Some(format!("DB{{{db_param}}}.DBX{{{base_param}+3}}.3").as_str())
    );
    // Command word and parameters are written by the scripts; the status is only read.
    assert_eq!(attr("Control").access, Access::ReadWrite);
    assert_eq!(attr("Config").access, Access::ReadWrite);
    assert_eq!(attr("Delay").access, Access::ReadWrite);
    assert_eq!(attr("MaxEU").access, Access::ReadWrite);
    assert_eq!(attr("Status").access, Access::Read);
    assert_eq!(attr("EUValue").access, Access::Read);
    // A linked trend limit is no attribute.
    assert!(t.attributes.iter().all(|a| !a.name.starts_with("EUValue_")));
    assert_eq!(attr("Alm_Faulted").alarms.len(), 1);

    let tr = &c
        .report
        .templates
        .iter()
        .find(|x| x.skipper == "CM_Valve")
        .expect("report");
    assert!(tr.unmapped_columns.is_empty(), "{:?}", tr.unmapped_columns);
    assert_eq!(tr.db_groups, 3);
    let notes = tr.notes.join("\n");
    assert!(notes.contains("me.Status.03"), "{notes}");
    assert!(notes.contains("IOAdr_Parameter"), "{notes}");
    assert!(!notes.contains("IOAdr_Status"), "{notes}");
    assert!(notes.contains("Alm_Faulted"), "{notes}");
    assert_eq!(inst(&c, "PV100102").device.as_deref(), Some("PLC1"));
}

#[test]
fn several_di_objects_for_one_plc() {
    let di = |name: &str| DiObject {
        name: name.into(),
        device: name.into(),
        scan_groups: vec!["Slow".into()],
        instances: 1,
        tags: 1,
        ..Default::default()
    };
    let list = [
        di("PLC1_Slow1"),
        di("PLC1_Slow3"),
        di("PLC2b"),
        di("PLC3_Fast"),
    ];
    let s = same_plc(&list, &BTreeMap::new());
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].name, "PLC1");
    assert_eq!(s[0].templates, vec!["PLC1_Slow1", "PLC1_Slow3"]);
    let mut mapped = BTreeMap::new();
    mapped.insert(
        "PLC1_Slow1".to_string(),
        DeviceMap {
            name: "PLC1".into(),
            address: None,
            rack: 0,
            slot: 2,
        },
    );
    assert!(same_plc(&list, &mapped).is_empty());
}

#[test]
fn locked_scripts_from_the_templates_file() {
    let templates = br#"{ "format": "skipper-galaxy-templates", "version": 1, "galaxy": "Demo",
      "templates": [
        { "name": "$KettleBase", "derived_from": "$UserDefined", "instances": 0,
          "scripts": [ { "name": "Init", "trigger_type": "Periodic", "execute": "me.Level = 0;" } ] },
        { "name": "$Kettle", "derived_from": "$KettleBase", "instances": 1,
          "scripts": [ { "name": "Init", "execute": "No Data" } ] }
      ] }"#;
    let (a, b) = (unit_file(), contained_file());
    let dump = parse_many(&[&a, &b, templates]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        dump.sections.len(),
        4,
        "the templates file is no dump section"
    );
    let c = convert(&dump, &Options::default());
    let tr = c
        .report
        .templates
        .iter()
        .find(|t| t.skipper == "Kettle")
        .expect("report");
    assert!(
        tr.scripts_without_code.is_empty(),
        "{:?}",
        tr.scripts_without_code
    );
    assert_eq!(tr.scripts_from_templates, 1);
    let init = tr.scripts.iter().find(|s| s.name == "Init").expect("Init");
    assert_eq!(init.text, "me.Level = 0;");
    assert_eq!(init.trigger, "Periodic");
    assert_eq!(
        c.report.templates_without_instances,
        vec!["$KettleBase".to_string()]
    );
}

/// A redundant DI object with its scan rates, and an SQL data object that writes a row
/// into a table when the PLC reports the end of a cleaning run (all names made up).
#[test]
fn redundant_plc_and_sql_table() {
    let di = format!(
        "; Created on: 1-1-2030 from Galaxy: Demo\n\
         :TEMPLATE=$RedundantDI\n\
         :{FIXED},DISourcePrimary(MxString),DISourceBackup(MxString),ScanGroupList(MxString[]),SwitchMax(MxInteger),Stat.Active(MxBoolean),Stat.UpdateRateCmd(MxInteger),Param.UpdateRateCmd(MxInteger)\n\
         PLC5,IO,Default,,,,,Redundant PLC,None,,{EMPTY_DEFS},PLC5_A,PLC5_B,\"Stat,Param\",-1,true,250,1000\n"
    );
    let sql_udas = r#""<UDAInfo><Attribute Name=""Line"" DataType=""MxInteger"" Category=""MxCategoryWriteable_USC_Lockable"" Security=""MxSecurityOperate"" IsArray=""false""/><Attribute Name=""Temp"" DataType=""MxFloat"" Category=""MxCategoryWriteable_USC_Lockable"" Security=""MxSecurityOperate"" IsArray=""false""/><Attribute Name=""Done"" DataType=""MxBoolean"" Category=""MxCategoryWriteable_USC_Lockable"" Security=""MxSecurityOperate"" IsArray=""false""/></UDAInfo>""#;
    let ext = r#""<ExtensionInfo><ObjectExtension><Extension Name=""Report"" ExtensionType=""ScriptExtension"" InheritedFromTagName=""""/></ObjectExtension><AttributeExtension/></ExtensionInfo>""#;
    let table = r#""<?xml version=""1.0"" encoding=""utf-16""?> \n<TABLE servername=""SRV1"" database=""Reports"" tablename=""dbo.Clean""> \n  <FIELD fieldname=""ID"" fieldtype=""Not Supported"" tag=""---"" primary=""1"" /> \n  <FIELD fieldname=""Line"" fieldtype=""Integer"" tag=""Me.Line"" /> \n  <FIELD fieldname=""Temp"" fieldtype=""Float"" tag=""Me.Temp"" /> \n</TABLE>""#;
    let sql = format!(
        "; Created on: 1-1-2030 from Galaxy: Demo\n\
         :TEMPLATE=$SqlReport\n\
         :Tagname,Area,SecurityGroup,Container,ContainedName,AliasName,IODevice,ShortDesc,ExecutionRelativeOrder,ExecutionRelatedObject,UDAs(MxBigString),Extensions(MxBigString),CmdData(MxBigString),Line(MxInteger),Temp(MxFloat),Done(MxBoolean),DBName(MxString),DBTableName(MxString),DBServerName(MxString),TableDef(MxBigString),UserPassword(MxString),UserName(MxString),AuthenticationMode(MxQualifiedEnum),DBAutoConnect(MxBoolean),DCMDiagnostics.QueryPeriod(MxInteger),Report.ExecuteText(MxBigString),Report.TriggerType(MxQualifiedEnum),Report.Expression(MxBigString),Line.InputSource(MxReferenceType),Temp.InputSource(MxReferenceType),Done.InputSource(MxReferenceType)\n\
         RP100100,Reports,Default,,,,,Cleaning report,None,,{sql_udas},{ext},,1,\"70,0\",false,Reports,dbo.Clean,SRV1,{table},S3cretCipherText,report_user,SQL Server Authentication,true,5000,\"Me.Done = false; \\nMe.AttrToTempCmd=true; \\nMe.TempToDBAppendCmd=true;\",WhileTrue,Me.Done,\"PLC5.stat.DB10,W2\",\"PLC5.Stat.DB10,REAL4\",\"PLC5.Stat.DB10,X0.1\"\n"
    );
    let (a, b) = (utf16(&di), utf16(&sql));
    let dump = parse_many(&[&a, &b]).unwrap_or_else(|e| panic!("{e}"));
    let mut opts = Options::default();
    opts.devices.insert(
        "PLC5".into(),
        DeviceMap {
            name: "PLC5".into(),
            address: Some("10.0.0.5".into()),
            rack: 0,
            slot: 2,
        },
    );
    let c = convert(&dump, &opts);

    // The DI object is a PLC, not a template, with its scan rates.
    assert!(c.templates.iter().all(|t| t.name != "RedundantDI"));
    assert!(c.instances.iter().all(|i| i.name != "PLC5"));
    let d = c
        .report
        .di_objects
        .iter()
        .find(|d| d.name == "PLC5")
        .expect("DI");
    assert!(d.in_dump);
    assert_eq!(d.primary.as_deref(), Some("PLC5_A"));
    assert_eq!(d.backup.as_deref(), Some("PLC5_B"));
    assert_eq!(d.scan_groups, vec!["Stat".to_string(), "Param".to_string()]);
    let dev = c.devices.iter().find(|x| x.name == "PLC5").expect("device");
    assert_eq!(dev.scan_groups.get("Stat"), Some(&250));
    assert_eq!(dev.scan_groups.get("Param"), Some(&1000));
    assert!(
        !dev.scan_groups.contains_key("stat"),
        "one spelling per group"
    );

    // The SQL object: its own attributes, not the connection settings; no login anywhere.
    let t = c
        .templates
        .iter()
        .find(|t| t.name == "SqlReport")
        .expect("template");
    let names: Vec<&str> = t.attributes.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Done", "Line", "Temp"]);
    assert!(t
        .attributes
        .iter()
        .all(|a| a.scan_group.as_deref() == Some("Stat")));
    let tr = c
        .report
        .templates
        .iter()
        .find(|t| t.skipper == "SqlReport")
        .expect("report");
    assert!(tr.unmapped_columns.is_empty(), "{:?}", tr.unmapped_columns);
    assert!(
        tr.skipped_attributes.is_empty(),
        "{:?}",
        tr.skipped_attributes
    );
    assert_eq!(
        tr.scripts[0].text,
        "Me.Done = false;\nMe.AttrToTempCmd=true;\nMe.TempToDBAppendCmd=true;"
    );
    let all = serde_json::to_string(&c).expect("json");
    assert!(!all.contains("S3cretCipherText") && !all.contains("report_user"));

    let s = &c.report.sql_tables[0];
    assert_eq!(s.object, "RP100100");
    assert_eq!(
        (s.database.as_str(), s.table.as_str()),
        ("Reports", "dbo.Clean")
    );
    assert_eq!(s.appended_by, vec!["Report".to_string()]);
    assert_eq!(
        s.statement,
        "INSERT INTO dbo.Clean (Line, Temp) VALUES ({me.Line}, {me.Temp})"
    );
}
