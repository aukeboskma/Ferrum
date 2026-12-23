//! CPU, memory, disks, network and temperature of this VM.

use serde_json::{json, Map, Value as Json};
use std::time::Instant;
use sysinfo::{Components, Disks, Networks, System};

pub struct Machine {
    sys: System,
    disks: Disks,
    nets: Networks,
    temps: Components,
    last: Instant,
}

/// File systems that are not real storage.
const SKIP_FS: &[&str] = &[
    "tmpfs", "devtmpfs", "overlay", "squashfs", "proc", "sysfs", "cgroup2", "ramfs", "efivarfs",
];

impl Machine {
    pub fn new() -> anyhow::Result<Machine> {
        let mut sys = System::new()?;
        sys.refresh_cpu_usage();
        Ok(Machine {
            sys,
            disks: Disks::new_with_refreshed_list()?,
            nets: Networks::new_with_refreshed_list()?,
            temps: Components::new_with_refreshed_list()?,
            last: Instant::now(),
        })
    }

    /// Figures since the previous call. `flat` gets the numbers that are kept as a trend.
    pub fn read(&mut self, flat: &mut Map<String, Json>) -> Json {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.disks.refresh(true);
        self.nets.refresh(true);
        self.temps.refresh(true);
        let secs = self.last.elapsed().as_secs_f64().max(0.001);
        self.last = Instant::now();

        let cores: Vec<f64> = self
            .sys
            .cpus()
            .iter()
            .map(|c| round(f64::from(c.usage())))
            .collect();
        let cpu = round(f64::from(self.sys.global_cpu_usage()));
        let cpu_max_core = cores.iter().copied().fold(0.0, f64::max);
        let load = System::load_average().unwrap_or(sysinfo::LoadAvg {
            one: 0.0,
            five: 0.0,
            fifteen: 0.0,
        });
        let mb = |b: u64| b as f64 / 1_048_576.0;
        let mem_total = mb(self.sys.total_memory());
        let mem_avail = mb(self.sys.available_memory());
        let mem_used = (mem_total - mem_avail).max(0.0);
        let mem_pct = pct(mem_used, mem_total);
        let swap_total = mb(self.sys.total_swap());
        let swap_used = mb(self.sys.used_swap());

        let mut disks = Vec::new();
        let mut disk_max = 0.0_f64;
        for d in self.disks.iter() {
            let fs = d.file_system().to_string_lossy().to_string();
            if SKIP_FS.contains(&fs.as_str()) || fs.starts_with("fuse") || d.total_space() == 0 {
                continue;
            }
            let gb = |b: u64| b as f64 / 1_073_741_824.0;
            let total = gb(d.total_space());
            let used = total - gb(d.available_space());
            let p = pct(used, total);
            disk_max = disk_max.max(p);
            let usage = d.usage();
            disks.push(json!({
                "mount": d.mount_point().to_string_lossy(),
                "fs": fs,
                "total_gb": round(total),
                "used_gb": round(used),
                "pct": p,
                "read_mbs": round(mb(usage.read_bytes) / secs),
                "write_mbs": round(mb(usage.written_bytes) / secs),
            }));
        }
        disks.sort_by(|a, b| a["mount"].as_str().cmp(&b["mount"].as_str()));
        disks.dedup_by(|a, b| a["mount"] == b["mount"]);

        let mut nets = Vec::new();
        let (mut rx, mut tx) = (0.0, 0.0);
        for (name, n) in self.nets.iter() {
            let name = name.to_string_lossy();
            if name == "lo" {
                continue;
            }
            let r = n.received() as f64 / 1024.0 / secs;
            let t = n.transmitted() as f64 / 1024.0 / secs;
            rx += r;
            tx += t;
            nets.push(json!({
                "iface": name,
                "rx_kbs": round(r),
                "tx_kbs": round(t),
                "errors": n.total_errors_on_received() + n.total_errors_on_transmitted(),
            }));
        }
        nets.sort_by(|a, b| a["iface"].as_str().cmp(&b["iface"].as_str()));
        let temp = self
            .temps
            .iter()
            .filter_map(|c| c.temperature())
            .map(f64::from)
            .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))));

        for (k, v) in [
            ("cpu", cpu),
            ("cpu_max_core", cpu_max_core),
            ("load1", round(load.one)),
            ("mem_pct", mem_pct),
            ("swap_pct", pct(swap_used, swap_total)),
            ("disk_max_pct", disk_max),
            ("net_rx_kbs", round(rx)),
            ("net_tx_kbs", round(tx)),
        ] {
            flat.insert(k.into(), json!(v));
        }
        json!({
            "cpu": cpu,
            "cpu_cores": cores,
            "cpu_max_core": cpu_max_core,
            "load": [round(load.one), round(load.five), round(load.fifteen)],
            "mem_total_mb": round(mem_total),
            "mem_used_mb": round(mem_used),
            "mem_pct": mem_pct,
            "swap_total_mb": round(swap_total),
            "swap_used_mb": round(swap_used),
            "disks": disks,
            "disk_max_pct": disk_max,
            "net": nets,
            "temp_max": temp.map(round),
            "uptime_s": System::uptime().unwrap_or(0),
        })
    }
}

fn round(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn pct(part: f64, total: f64) -> f64 {
    if total > 0.0 {
        round(part / total * 100.0)
    } else {
        0.0
    }
}
