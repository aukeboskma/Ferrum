//! Events with their reasons, as on the screen `/events`.

use super::*;
use crate::calc::events_page;

pub(super) async fn occurrences(
    State(st): State<St>,
    headers: HeaderMap,
    Query(r): Query<Reader>,
    Query(q): Query<PeriodQ>,
) -> Response {
    let job = match job(&st, &headers, &r, Role::Viewer) {
        Ok(j) => j,
        Err(r) => return r,
    };
    let events = async {
        let c = skipper_historian::connect(&st.historian_conn).await?;
        events_page::read(&st, &c, q.from, q.to, MAX_LIST).await
    };
    let events = match events.await {
        Ok(e) => e,
        Err(e) => return failed(e),
    };
    let cols = [
        "export.col.tag",
        "export.col.event_what",
        "export.col.event_began",
        "export.col.event_ended",
        "export.col.minutes",
        "export.col.event_group",
        "export.col.event_reason",
        "export.col.comment",
        "export.col.user",
    ];
    let text = |s: Option<String>| match s {
        Some(s) if !s.is_empty() => Cell::Text(s),
        _ => Cell::Empty,
    };
    let at = |ms: i64| DateTime::from_timestamp_millis(ms).unwrap_or_default();
    let cut = events.len() as i64 == MAX_LIST;
    let scope = Scope::asking(&st, &headers);
    let rows = events
        .into_iter()
        .filter(|e| scope.sees_tag(&e.tag))
        .map(|e| {
            vec![
                Cell::Text(e.tag),
                text(Some(e.description)),
                Cell::Time(at(e.began)),
                e.ended.map_or(Cell::Empty, |t| Cell::Time(at(t))),
                e.ended
                    .map_or(Cell::Empty, |t| Cell::minutes(at(e.began), at(t))),
                text(e.group),
                text(e.reason),
                text(Some(e.comment)),
                text(e.by),
            ]
        })
        .collect();
    let about = job.period(Some(q.from), Some(q.to));
    let table = Table::new(cols.iter().map(|c| job.col(c)).collect(), rows, cut);
    job.answer(&st, "occurrences", table, about).await
}
