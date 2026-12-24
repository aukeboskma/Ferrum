//! The loader must wait longer for an hour than the historian waits before it calls a
//! sample late. A sample that arrives between the two would otherwise be neither in the
//! hour when it is loaded nor in `backfill_range`, so the hour would never be loaded again.

use skipper_dwh::load::LAG_MARGIN;
use skipper_dwh::LoadConfig;
use skipper_historian::HistorianConfig;

#[test]
fn lag_exceeds_late_after() {
    let late_after =
        chrono::Duration::from_std(HistorianConfig::new("").late_after).expect("late_after");
    assert!(
        LoadConfig::default().lag >= late_after + LAG_MARGIN,
        "lag {} s, late_after {} s",
        LoadConfig::default().lag.num_seconds(),
        late_after.num_seconds()
    );
}
