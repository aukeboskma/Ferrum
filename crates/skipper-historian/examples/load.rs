//! Load test for the historian: N fast tags every second plus M slow tags every few seconds.
//!
//! ```text
//! cargo run --release -p skipper-historian --example load -- \
//!     "host=... dbname=skipper_history" --fast 25000 --slow 10000 --slow-every 15 --seconds 60
//! ```
//! Prints per second how many samples were offered and written, and whether the writer
//! keeps up (buffer stays small). Use a scratch database: it writes real rows.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use skipper_core::{Sample, Value};
use skipper_historian::{Historian, HistorianConfig};

fn arg(args: &[String], name: &str, default: u64) -> u64 {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(conn) = args.get(1).filter(|a| !a.starts_with("--")) else {
        eprintln!("usage: load <conn> [--fast N] [--slow M] [--slow-every S] [--seconds T]");
        return;
    };
    let fast = arg(&args, "--fast", 25_000) as usize;
    let slow = arg(&args, "--slow", 10_000) as usize;
    let slow_every = arg(&args, "--slow-every", 15).max(1);
    let seconds = arg(&args, "--seconds", 30);

    let names: Vec<Arc<str>> = (0..fast + slow)
        .map(|i| Arc::from(format!("Load.T{i:05}").as_str()))
        .collect();
    let h = Historian::start(HistorianConfig::new(conn.clone()));
    let stats = h.stats();
    let t0 = Instant::now();
    let mut offered = 0u64;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    for s in 0..seconds {
        tick.tick().await;
        let now = Utc::now();
        let n = if s % slow_every == 0 {
            fast + slow
        } else {
            fast
        };
        let batch = names[..n].iter().enumerate().map(|(i, t)| {
            let v = ((s as f64) * 0.1 + i as f64).sin() * 100.0;
            (t.clone(), Sample::good(Value::Real(v as f32), now))
        });
        h.record_many(batch).await;
        offered += n as u64;
        let st = stats.borrow().clone();
        println!(
            "{:>4}s offered {:>9} written {:>9} buffered {:>7} dropped {} {}",
            s + 1,
            offered,
            st.written,
            st.buffered,
            st.dropped,
            st.last_error.unwrap_or_default()
        );
    }
    h.flush().await;
    let el = t0.elapsed().as_secs_f64();
    let st = stats.borrow().clone();
    println!(
        "done: {} samples in {:.1} s = {:.0}/s written, timescale={}",
        st.written,
        el,
        st.written as f64 / el,
        st.timescale
    );
}
