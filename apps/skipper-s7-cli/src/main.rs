//! `skipper-s7`: test the Skipper S7 driver against a real PLC.
//!
//! ```text
//! skipper-s7 --host 192.168.0.10 info
//! skipper-s7 --host 192.168.0.10 read DB10.DBD4:REAL M10.0
//! skipper-s7 --host 192.168.0.10 write DB10.DBW2:INT 42
//! skipper-s7 --host 192.168.0.10 poll --interval 500 DB10.DBD4:REAL DB10.DBX0.0
//! skipper-s7 --host 192.168.0.10 bench --db 10 --count 1000 --seconds 30
//! ```
//!
//! Rack/slot default to 0/2 (S7-300). Use `--slot 3` for many S7-400s and `--slot 1` for S7-1500.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use skipper_core::Value;
use skipper_s7::{DriverConfig, LinkConfig, LinkState, S7Address, S7Driver, ScanGroup, TagDef};
use std::net::{SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "skipper-s7",
    version,
    about = "Test the Skipper S7 driver against a PLC"
)]
struct Cli {
    /// PLC address (IP or host name; port 102 unless given as host:port).
    #[arg(long, env = "SKIPPER_S7_HOST")]
    host: String,
    #[arg(long, default_value_t = 0)]
    rack: u8,
    /// CPU slot: 2 for S7-300, usually 3 for S7-400, 1 for S7-1500.
    #[arg(long, default_value_t = 2)]
    slot: u8,
    /// Requested PDU size; the PLC may negotiate a smaller one.
    #[arg(long, default_value_t = 960)]
    pdu: u16,
    /// Request timeout in milliseconds.
    #[arg(long, default_value_t = 2000)]
    timeout_ms: u64,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Connect and show PDU size, CPU type and run state.
    Info,
    /// Read one or more addresses once.
    Read { addresses: Vec<String> },
    /// Write one value.
    Write {
        address: String,
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    /// Poll addresses and print every change. Stop with Ctrl+C.
    Poll {
        #[arg(long, default_value_t = 1000)]
        interval: u64,
        addresses: Vec<String>,
    },
    /// Measure throughput: poll `count` WORD tags in one DB.
    Bench {
        #[arg(long)]
        db: u16,
        #[arg(long, default_value_t = 1000)]
        count: u32,
        /// Start byte in the DB.
        #[arg(long, default_value_t = 0)]
        start: u32,
        /// Scan interval in ms; 0 = as fast as possible.
        #[arg(long, default_value_t = 0)]
        interval: u64,
        #[arg(long, default_value_t = 10)]
        seconds: u64,
    },
}

fn resolve(host: &str) -> Result<SocketAddr> {
    let with_port = if host.contains(':') {
        host.to_string()
    } else {
        format!("{host}:102")
    };
    with_port
        .to_socket_addrs()?
        .next()
        .with_context(|| format!("cannot resolve {host}"))
}

fn parse_addrs(list: &[String]) -> Result<Vec<S7Address>> {
    if list.is_empty() {
        bail!("give at least one address, e.g. DB1.DBW0");
    }
    list.iter()
        .map(|s| s.parse::<S7Address>().map_err(anyhow::Error::from))
        .collect()
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let addr = resolve(&cli.host)?;
    let mut link = LinkConfig::new(addr, cli.rack, cli.slot);
    link.pdu_size = cli.pdu;
    link.request_timeout = Duration::from_millis(cli.timeout_ms);

    match cli.cmd {
        Cmd::Info => info(&link).await,
        Cmd::Read { addresses } => {
            let addrs = parse_addrs(&addresses)?;
            let driver = connected_driver(&link, Vec::new()).await?;
            for (a, r) in addrs.iter().zip(driver.read(addrs.clone()).await) {
                match r {
                    Ok(v) => println!("{a} = {v}"),
                    Err(e) => println!("{a}: ERROR {e}"),
                }
            }
            driver.shutdown().await;
            Ok(())
        }
        Cmd::Write { address, value } => {
            let a: S7Address = address.parse()?;
            let v = Value::parse_as(&value, a.data_type)?;
            let driver = connected_driver(&link, Vec::new()).await?;
            let r = driver
                .write(vec![(a.clone(), v.clone())])
                .await
                .pop()
                .unwrap_or(Ok(()));
            driver.shutdown().await;
            r?;
            println!("{a} := {v}");
            Ok(())
        }
        Cmd::Poll {
            interval,
            addresses,
        } => {
            let addrs = parse_addrs(&addresses)?;
            let tags = addrs
                .iter()
                .map(|a| TagDef::new(a.to_string(), a.clone()))
                .collect();
            let groups = vec![ScanGroup {
                name: "poll".into(),
                interval: Duration::from_millis(interval),
                tags,
            }];
            let driver = S7Driver::spawn(driver_config(&link, groups));
            let mut rx = driver.subscribe();
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    b = rx.recv() => match b {
                        Ok(batch) => for u in batch.iter() {
                            let v = u.sample.value.as_ref().map(ToString::to_string).unwrap_or_else(|| "-".into());
                            println!("{} {} = {} [{}]", u.sample.timestamp.format("%H:%M:%S%.3f"), u.tag, v, u.sample.quality);
                        },
                        Err(e) => eprintln!("({e})"),
                    }
                }
            }
            driver.shutdown().await;
            Ok(())
        }
        Cmd::Bench {
            db,
            count,
            start,
            interval,
            seconds,
        } => {
            let tags = (0..count)
                .map(|i| {
                    let a: S7Address = format!("DB{db}.DBW{}", start + i * 2).parse()?;
                    Ok(TagDef::new(a.to_string(), a))
                })
                .collect::<Result<Vec<_>>>()?;
            let groups = vec![ScanGroup {
                name: "bench".into(),
                interval: Duration::from_millis(interval.max(1)),
                tags,
            }];
            let driver = connected_driver(&link, groups).await?;
            let s0 = driver.status().borrow().clone();
            let t0 = Instant::now();
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let s1 = driver.status().borrow().clone();
            let dt = t0.elapsed().as_secs_f64();
            let cycles = (s1.cycles - s0.cycles) as f64;
            let jobs = (s1.jobs - s0.jobs) as f64;
            println!("tags:            {count}");
            println!("link:            {:?}", s1.state);
            println!("cycles/s:        {:.1}", cycles / dt);
            println!("tags/s:          {:.0}", cycles * f64::from(count) / dt);
            println!("jobs per cycle:  {:.1}", jobs / cycles.max(1.0));
            println!("avg cycle:       {:.1} ms", dt * 1000.0 / cycles.max(1.0));
            println!("item errors:     {}", s1.item_errors - s0.item_errors);
            println!("overruns:        {}", s1.overruns - s0.overruns);
            driver.shutdown().await;
            Ok(())
        }
    }
}

fn driver_config(link: &LinkConfig, groups: Vec<ScanGroup>) -> DriverConfig {
    let mut cfg = DriverConfig::new("cli", link.clone());
    cfg.groups = groups;
    cfg
}

/// Spawn a driver and wait until it is connected (or report why not).
async fn connected_driver(link: &LinkConfig, groups: Vec<ScanGroup>) -> Result<S7Driver> {
    let driver = S7Driver::spawn(driver_config(link, groups));
    let mut st = driver.status();
    let deadline = tokio::time::Instant::now() + link.connect_timeout + Duration::from_secs(1);
    loop {
        match &st.borrow_and_update().state {
            LinkState::Connected { .. } => return Ok(driver),
            LinkState::Disconnected { error, .. } => {
                bail!("cannot connect to {}: {error}", link.addr)
            }
            _ => {}
        }
        if tokio::time::timeout_at(deadline, st.changed())
            .await
            .is_err()
        {
            bail!("cannot connect to {}: timeout", link.addr);
        }
    }
}

async fn info(link: &LinkConfig) -> Result<()> {
    let t0 = Instant::now();
    let l = skipper_s7::S7Link::connect(link)
        .await
        .with_context(|| format!("connect to {}", link.addr))?;
    println!(
        "connected to {} (rack {}, slot {}) in {} ms",
        link.addr,
        link.rack,
        link.slot,
        t0.elapsed().as_millis()
    );
    println!("negotiated PDU size: {} bytes", l.pdu_size());
    drop(l);

    // CPU identification via snap7-client's SZL helpers (separate connection).
    let params = snap7_params(link);
    match snap7_client::S7Client::connect(link.addr, params).await {
        Ok(c) => {
            match c.get_order_code().await {
                Ok(o) => println!("order code: {o:?}"),
                Err(e) => println!("order code: n/a ({e})"),
            }
            match c.get_cpu_info().await {
                Ok(i) => println!("CPU info: {i:?}"),
                Err(e) => println!("CPU info: n/a ({e})"),
            }
            match c.get_plc_status().await {
                Ok(s) => println!("run state: {s:?}"),
                Err(e) => println!("run state: n/a ({e})"),
            }
        }
        Err(e) => println!("CPU details not available: {e}"),
    }
    Ok(())
}

fn snap7_params(link: &LinkConfig) -> snap7_client::ConnectParams {
    snap7_client::ConnectParams {
        rack: link.rack,
        slot: link.slot,
        pdu_size: link.pdu_size,
        connect_timeout: link.connect_timeout,
        request_timeout: link.request_timeout,
    }
}
