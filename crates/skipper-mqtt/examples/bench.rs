//! Load test: the simulated plant (skipper-sim) plus random-walk tags feeds the
//! publisher at a chosen rate; reports how much CPU publishing costs, for
//! Skipper and for the broker.
//!
//! ```text
//! mosquitto -d -p 1883
//! cargo run --release -p skipper-mqtt --example bench -- \
//!     --extra-tags 25000 --publish-percent 10 --seconds 20 --broker-pid $(pgrep -n mosquitto)
//! ```
//!
//! Each run measures twice: first without publisher (simulation only, the
//! baseline), then with publisher. The difference is the cost of MQTT.

#![allow(clippy::unwrap_used)]

use anyhow::Result;
use chrono::{Duration as CDuration, Utc};
use clap::Parser;
use skipper_mqtt::{MqttConfig, Publisher, Sources, TagTopic, TopicPlan};
use skipper_s7::TagUpdate;
use skipper_sim::{Plant, PlantConfig};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 1883)]
    port: u16,
    /// Analog tags on top of the dairy plant, like noisy PLC values.
    #[arg(long, default_value_t = 25_000)]
    extra_tags: usize,
    /// Share of the analog tags that changes every second (the S7 driver only
    /// reports changes; 100 = all of them every second).
    #[arg(long, default_value_t = 100.0)]
    change_percent: f64,
    /// Share of the tags with *publish* on.
    #[arg(long, default_value_t = 10.0)]
    publish_percent: f64,
    /// Publish deadband for the random-walk tags (0 = every change).
    #[arg(long, default_value_t = 0.0)]
    deadband: f64,
    #[arg(long, default_value_t = 200)]
    flush_ms: u64,
    #[arg(long, default_value_t = 0)]
    qos: u8,
    #[arg(long, default_value_t = 20)]
    seconds: u64,
    /// PID of the broker, to report its CPU use as well.
    #[arg(long)]
    broker_pid: Option<u32>,
}

/// CPU seconds (user + system) of a process from /proc.
fn cpu(pid: Option<u32>) -> f64 {
    let path = pid.map_or_else(
        || "/proc/self/stat".to_string(),
        |p| format!("/proc/{p}/stat"),
    );
    let Ok(s) = std::fs::read_to_string(path) else {
        return 0.0;
    };
    let after = s.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks: f64 = f.get(11).and_then(|x| x.parse().ok()).unwrap_or(0.0)
        + f.get(12).and_then(|x| x.parse().ok()).unwrap_or(0.0);
    ticks / 100.0
}

struct Run {
    changes: u64,
    cpu_self: f64,
    cpu_broker: f64,
    secs: f64,
}

async fn run(args: &Args, publish: bool) -> Result<(Run, Option<skipper_mqtt::MqttStatus>)> {
    let mut plant = Plant::new(PlantConfig {
        seed: 1,
        extra_tags: 0,
        max_interval_s: 900,
    });
    let mut tags: Vec<(Arc<str>, String)> = plant
        .tags()
        .iter()
        .map(|t| (t.name.clone(), t.eng_unit.to_string()))
        .collect();
    let analog: Vec<Arc<str>> = (0..args.extra_tags)
        .map(|i| Arc::from(format!("Hal{}.Lijn{}.TT{:05}.PV", i % 4, i % 25, i).as_str()))
        .collect();
    tags.extend(analog.iter().map(|n| (n.clone(), "°C".to_string())));
    let mut walk: Vec<f32> = (0..args.extra_tags)
        .map(|i| 20.0 + (i % 60) as f32)
        .collect();
    let mut rng: u64 = 0x9E37_79B9_7F4A_7C15;
    let every = (100.0 / args.publish_percent.max(0.001)).round().max(1.0) as usize;
    let plan: TopicPlan = tags
        .iter()
        .enumerate()
        .map(|(i, (name, unit))| {
            let path = name.replace('.', "/");
            (
                name.clone(),
                TagTopic {
                    topic: format!("bench/{path}"),
                    publish: i % every == 0,
                    deadband: (args.deadband > 0.0).then_some(args.deadband),
                    unit: (!unit.is_empty()).then(|| unit.clone()),
                },
            )
        })
        .collect();
    let published_tags = plan.values().filter(|t| t.publish).count();
    let (vtx, _) = broadcast::channel::<Arc<Vec<TagUpdate>>>(4096);
    let (_atx, arx) = broadcast::channel(16);
    let publisher = if publish {
        let cfg: MqttConfig = serde_json::from_value(serde_json::json!({
            "host": args.host, "port": args.port, "tls": false, "flush_ms": args.flush_ms,
            "qos": args.qos, "prefix": "bench", "queue": 50_000,
        }))?;
        let p = Publisher::spawn(
            cfg,
            "bench".into(),
            Arc::new(plan),
            Sources {
                values: vtx.subscribe(),
                alarms: arx,
                snapshot: Arc::new(Vec::new),
                alarm_list: Arc::new(Vec::new),
                alarm_classes: Arc::new(|| vec![250, 500, 750, 999]),
            },
            Arc::default(),
        )?;
        let st = p.status();
        for _ in 0..100 {
            if st.borrow().connected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Some(p)
    } else {
        None
    };
    let dev: Arc<str> = Arc::from("SIM");
    let mut sim_time = Utc::now() - CDuration::days(1);
    // Warm up: first tick publishes every tag once.
    let _ = plant.tick(sim_time, 1.0);
    let (c0, b0, t0) = (cpu(None), cpu(args.broker_pid), Instant::now());
    let mut changes = 0u64;
    // Ten reads per second, like a 100 ms scan group; each moves a tenth of the tags.
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut slot = 0usize;
    let end = Instant::now() + Duration::from_secs(args.seconds);
    while Instant::now() < end {
        tick.tick().await;
        let now = Utc::now();
        let mut samples = Vec::new();
        if slot % 10 == 0 {
            sim_time += CDuration::seconds(1);
            samples = plant.tick(sim_time, 1.0).0;
        }
        let threshold = (args.change_percent / 100.0 * u32::MAX as f64) as u64;
        for i in (slot % 10..analog.len()).step_by(10) {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            if (rng & 0xFFFF_FFFF) <= threshold {
                let step = ((rng >> 32) % 1000) as f32 / 1000.0 - 0.5;
                walk[i] = (walk[i] + step * 0.4).clamp(0.0, 150.0);
                samples.push((
                    analog[i].clone(),
                    skipper_core::Sample::good(skipper_core::Value::Real(walk[i]), now),
                ));
            }
        }
        slot += 1;
        changes += samples.len() as u64;
        let batch: Vec<TagUpdate> = samples
            .into_iter()
            .map(|(tag, mut s)| {
                s.timestamp = now;
                TagUpdate {
                    device: dev.clone(),
                    tag,
                    sample: s,
                }
            })
            .collect();
        // Like the S7 driver: one batch per PLC read (30 PLCs).
        for chunk in batch.chunks(batch.len().div_ceil(30).max(1)) {
            let _ = vtx.send(Arc::new(chunk.to_vec()));
        }
    }
    // Let the last flush go out before measuring.
    tokio::time::sleep(Duration::from_millis(args.flush_ms + 300)).await;
    let r = Run {
        changes,
        cpu_self: cpu(None) - c0,
        cpu_broker: cpu(args.broker_pid) - b0,
        secs: t0.elapsed().as_secs_f64(),
    };
    let status = publisher.as_ref().map(|p| p.status().borrow().clone());
    if let Some(p) = publisher {
        p.shutdown().await;
    }
    println!(
        "  {}: {} tags, {} with publish, {:.0} changes/s in",
        if publish {
            "with publisher"
        } else {
            "baseline      "
        },
        tags.len(),
        published_tags,
        r.changes as f64 / r.secs
    );
    Ok((r, status))
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let (base, _) = run(&args, false).await?;
    let (with, st) = run(&args, true).await?;
    let st = st.unwrap_or_default();
    let pct = |c: f64, s: f64| 100.0 * c / s;
    let msgs = st.published as f64 / with.secs;
    println!(
        "\nresult: {:.0} messages/s to the broker (suppressed by deadband {}, coalesced {})",
        msgs, st.suppressed, st.coalesced
    );
    println!(
        "  CPU simulation only : {:5.1} % of one core",
        pct(base.cpu_self, base.secs)
    );
    println!(
        "  CPU with publisher  : {:5.1} % of one core  -> publisher costs {:.1} %",
        pct(with.cpu_self, with.secs),
        pct(with.cpu_self, with.secs) - pct(base.cpu_self, base.secs)
    );
    if args.broker_pid.is_some() {
        println!(
            "  CPU broker          : {:5.1} % of one core",
            pct(with.cpu_broker, with.secs)
        );
    }
    if let Some(e) = st.last_error {
        println!("  last error: {e}");
    }
    Ok(())
}
