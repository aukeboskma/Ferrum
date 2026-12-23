use skipper_step7::{layouts, symbols, DbLayout, Source};

fn all() -> (Vec<DbLayout>, Vec<String>) {
    let src = Source::parse(include_str!("data/bron.awl")).unwrap_or_else(|e| panic!("{e}"));
    let sym = symbols::parse(include_str!("data/symbolen.sdf"));
    layouts(&src, &sym)
}

fn addr(l: &DbLayout, path: &str) -> String {
    l.members
        .iter()
        .find(|m| m.path == path)
        .map(|m| m.address.to_string())
        .unwrap_or_else(|| panic!("{path} not in {}", l.name))
}

fn db<'a>(all: &'a [DbLayout], name: &str) -> &'a DbLayout {
    all.iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("{name} missing"))
}

#[test]
fn struct_db_with_udt_array() {
    let (dbs, problems) = all();
    assert!(problems.is_empty(), "{problems:?}");
    let d = db(&dbs, "DB_Motoren");
    assert_eq!(d.number, Some(10));
    assert_eq!(d.size, 80);
    let a = |p| addr(d, p);
    assert_eq!(a("M[1].Run"), "DB10.DBX0.0");
    assert_eq!(a("M[1].Fault"), "DB10.DBX0.1");
    assert_eq!(a("M[1].Speed"), "DB10.DBD2:REAL");
    assert_eq!(a("M[1].Name"), "DB10.DBB6:STRING[16]");
    assert_eq!(a("M[2].Run"), "DB10.DBX24.0");
    assert_eq!(a("M[3].Speed"), "DB10.DBD50:REAL");
    assert_eq!(a("Spare"), "DB10.DBW72:INT");
    assert_eq!(a("Flags[0]"), "DB10.DBX74.0");
    assert_eq!(a("Flags[9]"), "DB10.DBX75.1");
    assert_eq!(a("S.A"), "DB10.DBB76");
    assert_eq!(a("S.B"), "DB10.DBW78");
    let speed = d.members.iter().find(|m| m.path == "M[1].Speed");
    assert_eq!(speed.map(|m| m.comment.as_str()), Some("Toerental in rpm"));
}

#[test]
fn instance_db_with_multi_instance() {
    let (dbs, _) = all();
    let d = db(&dbs, "P101");
    assert_eq!(d.number, Some(20));
    let a = |p| addr(d, p);
    assert_eq!(a("Start"), "DB20.DBX0.0");
    assert_eq!(a("Running"), "DB20.DBX2.0");
    assert_eq!(a("Sp"), "DB20.DBD4:REAL");
    // Cfg is a 6-byte pointer (IN_OUT of a UDT): not a tag.
    assert!(!d.members.iter().any(|m| m.path.starts_with("Cfg")));
    assert_eq!(a("Teller"), "DB20.DBW14:INT");
    assert_eq!(a("Sub.Open"), "DB20.DBX16.0");
    assert_eq!(a("Sub.IsOpen"), "DB20.DBX18.0");
}

#[test]
fn db_of_udt_type() {
    let (dbs, _) = all();
    let d = db(&dbs, "DB 30");
    assert_eq!((d.number, d.size), (Some(30), 24));
    assert_eq!(addr(d, "Speed"), "DB30.DBD2:REAL");
}

#[test]
fn unknown_number_is_reported() {
    let src = Source::parse(include_str!("data/bron.awl")).unwrap_or_else(|e| panic!("{e}"));
    let (dbs, problems) = layouts(&src, &[]);
    assert_eq!(dbs.len(), 3);
    assert!(problems.iter().any(|p| p.contains("DB_Motoren")));
}

#[test]
fn syntax_error_has_line() {
    let e = Source::parse("TYPE \"X\"\nSTRUCT\n a : FOO ;\nEND_STRUCT;\nEND_TYPE\n");
    assert!(
        matches!(e, Err(skipper_step7::AwlError::Syntax { line: 3, .. })),
        "{e:?}"
    );
}

#[test]
fn unterminated_quote_keeps_line_count() {
    // An apostrophe in a TITLE must not eat the newline: the error is on line 7.
    let src = "FUNCTION FC 1 : VOID\nTITLE =Don't stop\nBEGIN\nEND_FUNCTION\n\
               TYPE \"X\"\nSTRUCT\n a : FOO ;\nEND_STRUCT;\nEND_TYPE\n";
    let e = Source::parse(src).expect_err("should fail");
    assert!(e.to_string().starts_with("line 7:"), "{e}");
}

#[test]
fn block_comments_are_skipped() {
    // Generated sources end with ProDiag XML in a (* ... *) comment that mentions Type=.
    let src = "TYPE \"X\"\nSTRUCT\n a : INT ;\nEND_STRUCT;\nEND_TYPE\n\
               (*$PDIAG <?xml version='1.0'?>\n<Unit Block=\"FB1\" Type=\"14\" Num=\"1\">\n\
               TYPE DATA_BLOCK FUNCTION_BLOCK *)\n\
               DATA_BLOCK DB 5\nSTRUCT\n b : \"X\" ;\nEND_STRUCT;\nBEGIN\nEND_DATA_BLOCK\n";
    let s = Source::parse(src).unwrap_or_else(|e| panic!("{e}"));
    let (dbs, _) = skipper_step7::layouts(&s, &[]);
    let db = dbs.iter().find(|d| d.number == Some(5)).expect("DB 5");
    assert_eq!(db.members[0].path, "b.a");
}
