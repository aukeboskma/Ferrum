//! From four alarm priorities to the scale of 1 to 999: the stored definitions once, and
//! import files made before the change.

use serde_json::Value as Json;
use skipper_core::alarm::from_four_priorities;
use tokio_postgres::Transaction;

/// Calls `f` for the priority of every alarm in a definition (or a whole file).
fn each(v: &mut Json, f: &mut impl FnMut(&mut Json)) {
    match v {
        Json::Array(a) => a.iter_mut().for_each(|x| each(x, f)),
        Json::Object(o) => {
            for (k, x) in o.iter_mut() {
                match x {
                    Json::Array(alarms) if k == "alarms" => {
                        for p in alarms.iter_mut().filter_map(|a| a.get_mut("priority")) {
                            f(p);
                        }
                    }
                    _ => each(x, f),
                }
            }
        }
        _ => {}
    }
}

/// Number of priorities changed.
fn convert(v: &mut Json) -> usize {
    let mut n = 0;
    each(v, &mut |p| {
        let old = p.as_u64().and_then(|x| u16::try_from(x).ok());
        if let Some(old) = old.filter(|x| from_four_priorities(*x) != *x) {
            *p = from_four_priorities(old).into();
            n += 1;
        }
    });
    n
}

/// An import file in which no alarm has a priority above 4 is from the time of the four
/// priorities: convert it. Returns how many alarms changed.
pub fn upgrade_import(file: &mut Json) -> usize {
    let mut highest = 0;
    each(file, &mut |p| {
        highest = highest.max(p.as_u64().unwrap_or(0));
    });
    if highest > 4 {
        return 0;
    }
    convert(file)
}

/// All versions of all objects, so that comparing two versions shows no difference that
/// nobody made. Has its own entry in `skipper_schema`.
pub(crate) async fn migrate(tx: &Transaction<'_>) -> Result<(), tokio_postgres::Error> {
    let new = tx
        .execute(
            "INSERT INTO skipper_schema (component, version) VALUES ('alarm_priorities', 1)
             ON CONFLICT DO NOTHING",
            &[],
        )
        .await?;
    if new == 0 {
        return Ok(());
    }
    let rows = tx
        .query(
            "SELECT kind, name, version, definition FROM object_version
              WHERE definition::text LIKE '%\"alarms\"%'",
            &[],
        )
        .await?;
    for r in rows {
        let mut d: Json = r.get(3);
        if convert(&mut d) > 0 {
            tx.execute(
                "UPDATE object_version SET definition = $4
                  WHERE kind = $1 AND name = $2 AND version = $3",
                &[
                    &r.get::<_, String>(0),
                    &r.get::<_, String>(1),
                    &r.get::<_, String>(2),
                    &d,
                ],
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_import_files_are_converted() {
        let mut old = json!({
            "templates": [{ "attributes": [{ "alarms": [{ "priority": 1 }, { "priority": 3 }] }] }],
            "instances": [{ "overrides": { "Fault": { "alarms": [{ "priority": 4 }] } }, "priority": 2 }],
        });
        assert_eq!(upgrade_import(&mut old), 3);
        assert_eq!(
            old["templates"][0]["attributes"][0]["alarms"][1]["priority"],
            600
        );
        assert_eq!(
            old["instances"][0]["overrides"]["Fault"]["alarms"][0]["priority"],
            900
        );
        assert_eq!(old["instances"][0]["priority"], 2);
        // Not twice, and not in a file that uses the whole scale.
        assert_eq!(upgrade_import(&mut old), 0);
        let mut new = json!({ "alarms": [{ "priority": 2 }, { "priority": 500 }] });
        assert_eq!(upgrade_import(&mut new), 0);
    }
}
