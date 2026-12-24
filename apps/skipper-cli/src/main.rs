//! `skipper`: engineering from the command line (until the GUI exists, and for scripts).
//!
//! ```text
//! export SKIPPER_CONFIG_DB="host=... dbname=skipper_config"
//! export SKIPPER_AUDIT_DB="host=... dbname=skipper_audit"
//! skipper import library.json                 # templates, devices, instances (JSON)
//! skipper import pompen.csv                   # instances (CSV, e.g. from Excel)
//! skipper series --name 'P{n:03}' --template Pomp --from 1 --to 50 \
//!        --device PLC1 --parent Tank1 --param db=10 --param base=0+20
//! skipper validate
//! skipper deploy --node logger1 --dry-run
//! skipper deploy --node logger1 --comment "storingsbits toegevoegd"
//! skipper history instance P001
//! skipper running --node logger1
//! skipper export --csv > instanties.csv
//! skipper dexpi plant.xml --map dexpi-mapping.toml --csv voorstel.csv
//! skipper step7 --symbols symbolen.sdf --csv tags.csv bron1.awl bron2.awl
//! ```
//!
//! Every save and deploy is written to the audit database.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use skipper_audit::{AuditEvent, AuditLog, Category};
use skipper_config::{Changes, ConfigStore, Kind, Saved};
use skipper_model::bulk::{self, SeriesParam};
use skipper_model::deploy::DeployStep;
use skipper_model::resolve::Resolver;
use skipper_model::EquipmentLevel;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "skipper", version, about = "Skipper engineering command line")]
struct Cli {
    /// Configuration database (not needed for `step7`).
    #[arg(long, env = "SKIPPER_CONFIG_DB")]
    config_db: Option<String>,
    #[arg(long, env = "SKIPPER_AUDIT_DB")]
    audit_db: Option<String>,
    /// Who makes the change (recorded in versions and audit).
    #[arg(long, env = "SKIPPER_USER", default_value_t = whoami())]
    user: String,
    #[command(subcommand)]
    cmd: Cmd,
}

fn whoami() -> String {
    std::env::var("USER").unwrap_or_else(|_| "unknown".into())
}

#[derive(Subcommand)]
enum Cmd {
    /// Import templates/devices/instances from JSON, or instances from CSV.
    Import {
        file: PathBuf,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Create a numbered series of instances.
    Series {
        /// Name pattern, `{n}` or `{n:03}` is replaced by the number.
        #[arg(long)]
        name: String,
        #[arg(long)]
        template: String,
        #[arg(long)]
        from: i64,
        #[arg(long)]
        to: i64,
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        parent: Option<String>,
        /// `key=value` (fixed) or `key=start+step` (per number). Repeat for more.
        #[arg(long = "param")]
        params: Vec<String>,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Delete instances.
    Delete {
        names: Vec<String>,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Check the configured model.
    Validate,
    /// List the tags the configured model produces.
    Tags,
    /// Export the configured model (JSON, or instances as CSV).
    Export {
        #[arg(long)]
        csv: bool,
    },
    /// Deploy the configured model to a runtime node.
    Deploy {
        #[arg(long)]
        node: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Version history of one object.
    History { kind: String, name: String },
    /// Propose instances from a DEXPI 2.0 P&ID export (equipment, instruments, valves).
    /// Instances that already exist are left untouched.
    Dexpi {
        file: PathBuf,
        /// Mapping (TOML or JSON): DEXPI class / ISA letters -> template, hierarchy.
        #[arg(long)]
        map: PathBuf,
        /// Write the proposal as CSV, to complete device and parameters in Excel
        /// and then load with `skipper import`.
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    /// AVEVA System Platform import: a Galaxy dump (CSV) to Skipper templates, objects and
    /// PLCs. Writes a JSON file for `skipper import` (or the Import button in /eng) and
    /// prints what could not be mapped one to one. Needs no database.
    Aveva {
        /// Galaxy dump file(s) (Galaxy > Export > Galaxy Dump in the AVEVA IDE); a unit and
        /// its contained objects exported separately are read together. `templates.json`
        /// of the Galaxy export tool adds the code of locked scripts.
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Options (JSON): DI object -> PLC mapping, template names, levels, ...
        #[arg(long)]
        options: Option<PathBuf>,
        /// Where to write the result (`{"templates":..,"devices":..,"instances":..}`).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Also write the full report as JSON.
        #[arg(long)]
        report: Option<PathBuf>,
    },
    /// STEP 7 Classic import: symbol table and AWL sources to tags with absolute addresses.
    /// Writes `name;address;group;comment`, the runtime's tag CSV format.
    Step7 {
        /// AWL sources with UDTs, DBs and FBs (SIMATIC Manager: Generate Source).
        sources: Vec<PathBuf>,
        /// Symbol table export (.SDF, .ASC or .SEQ).
        #[arg(long)]
        symbols: Option<PathBuf>,
        /// Only these DBs (symbolic name or `DB 10`); repeat for more.
        #[arg(long = "db")]
        dbs: Vec<String>,
        /// Also list I/Q/M/T/C operands from the symbol table.
        #[arg(long)]
        operands: bool,
        /// Scan group to put in the CSV.
        #[arg(long, default_value = "default")]
        group: String,
        /// Output file (default: standard output).
        #[arg(long)]
        csv: Option<PathBuf>,
        /// Program with standard unit blocks: write templates and instances for tanks, lines,
        /// transfers and control modules (valves, motors, I/O, PID, totalisers) to this JSON
        /// file (for `skipper import`) instead of a tag CSV.
        #[arg(long)]
        units: Option<PathBuf>,
        /// Program with standard unit blocks: write the parameters of valves, motors, units,
        /// ... with address and source value to this CSV instead of a tag CSV. A name
        /// ending in `.json` gives templates and objects for `skipper import` instead,
        /// with every attribute marked as a parameter (daily backup in the runtime).
        /// `--db` picks other DBs than those named `..._Par`. Together with `--units` the
        /// parameters go under the object of the same device; load the `--units` file first.
        #[arg(long)]
        parameters: Option<PathBuf>,
        /// PLC name for the instances (with --units or --parameters).
        #[arg(long, default_value = "PLC1")]
        device: String,
        /// Area instance to put the objects in (with --units or --parameters).
        #[arg(long)]
        area: Option<String>,
        /// PLC IP address: also write the device (with --units or --parameters).
        #[arg(long)]
        address: Option<String>,
        /// PLC rack and slot (S7-400 CPUs are usually in slot 3).
        #[arg(long, default_value_t = 0)]
        rack: u8,
        #[arg(long, default_value_t = 3)]
        slot: u8,
    },
    /// Which object versions a node reports as running.
    Running {
        #[arg(long)]
        node: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let cli = Cli::parse();
    if let Cmd::Step7 {
        sources,
        symbols,
        dbs,
        operands,
        group,
        csv,
        units,
        parameters,
        device,
        area,
        address,
        rack,
        slot,
    } = &cli.cmd
    {
        let plc = address.as_ref().map(|a| skipper_model::Device {
            name: device.clone(),
            kind: skipper_model::DeviceKind::S7 {
                address: a.clone(),
                rack: *rack,
                slot: *slot,
                pdu_size: None,
            },
            scan_groups: [("default".to_string(), 1000)].into(),
            enabled: true,
        });
        let mut status = None;
        if let Some(out) = units {
            status = Some(step7_units(
                sources,
                symbols.as_deref(),
                out,
                device,
                area.as_deref(),
                plc.clone(),
            )?);
        }
        if let Some(out) = parameters {
            let opts = skipper_step7::units::Options {
                device: device.clone(),
                area: area.clone(),
            };
            let status = status.as_ref();
            return step7_parameters(sources, symbols.as_deref(), dbs, out, &opts, plc, status);
        }
        if units.is_some() {
            return Ok(());
        }
        return step7(
            sources,
            symbols.as_deref(),
            dbs,
            *operands,
            group,
            csv.as_deref(),
        );
    }
    if let Cmd::Aveva {
        files,
        options,
        out,
        report,
    } = &cli.cmd
    {
        return aveva(files, options.as_deref(), out.as_deref(), report.as_deref());
    }
    let Some(config_db) = &cli.config_db else {
        bail!("set --config-db or SKIPPER_CONFIG_DB");
    };
    let store = ConfigStore::connect(config_db)
        .await
        .context("configuration database")?;
    let audit = match &cli.audit_db {
        Some(c) => Some(AuditLog::connect(c).await.context("audit database")?),
        None => None,
    };
    let user = cli.user.clone();

    match cli.cmd {
        Cmd::Import { file, comment } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("read {}", file.display()))?;
            let changes = if file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
            {
                Changes {
                    instances: bulk::from_csv(&text)?,
                    ..Default::default()
                }
            } else {
                let mut file: serde_json::Value = serde_json::from_str(&text)?;
                let n = skipper_config::priorities::upgrade_import(&mut file);
                if n > 0 {
                    println!("{n} alarm priorities converted from 1-4 to the scale of 1 to 999");
                }
                serde_json::from_value::<Changes>(file).context(
                    "JSON must look like {\"templates\":[..],\"devices\":[..],\"instances\":[..]}",
                )?
            };
            let saved = store.save(&changes, &user, comment.as_deref()).await?;
            report(&saved, audit.as_ref(), &user, comment.as_deref()).await;
        }
        Cmd::Dexpi { file, map, csv } => {
            let xml = std::fs::read_to_string(&file)
                .with_context(|| format!("read {}", file.display()))?;
            let inv = skipper_dexpi::Inventory::parse(&xml)?;
            let map_text =
                std::fs::read_to_string(&map).with_context(|| format!("read {}", map.display()))?;
            let mapping: skipper_dexpi::Mapping = if map
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                serde_json::from_str(&map_text)?
            } else {
                toml::from_str(&map_text).with_context(|| format!("parse {}", map.display()))?
            };
            let model = store.configured().await?;
            let levels: HashMap<String, EquipmentLevel> = model
                .templates
                .iter()
                .map(|t| (t.name.clone(), t.level))
                .collect();
            let root_level = mapping
                .hierarchy
                .as_ref()
                .and_then(|h| h.root.as_deref())
                .and_then(|r| model.instances.iter().find(|i| i.name == r))
                .and_then(|i| levels.get(&i.template).copied());
            let plan = mapping.plan(&inv, &levels, root_level)?;

            println!(
                "{} (DEXPI {}): {} equipment, {} instruments, {} valves/components with a tag",
                inv.name,
                inv.version.as_deref().unwrap_or("?"),
                inv.equipment.len(),
                inv.instruments.len(),
                inv.components.len()
            );
            println!(
                "  without a usable tag: {} equipment, {} instruments, {} components",
                inv.untagged_equipment, inv.untagged_instruments, inv.untagged_components
            );
            let existing: HashSet<&str> = model.instances.iter().map(|i| i.name.as_str()).collect();
            let (new, kept): (Vec<_>, Vec<_>) = plan
                .instances
                .into_iter()
                .partition(|i| !existing.contains(i.name.as_str()));
            let mut per_template = BTreeMap::<&str, usize>::new();
            for i in &new {
                *per_template.entry(i.template.as_str()).or_default() += 1;
            }
            println!("proposal: {} new instances {per_template:?}", new.len());
            if !kept.is_empty() {
                println!("  {} already configured, left untouched", kept.len());
            }
            if !plan.unmapped.is_empty() {
                println!(
                    "  no template in the mapping (skipped): {:?}",
                    plan.unmapped
                );
            }
            if !plan.duplicates.is_empty() {
                println!(
                    "  {} tags appear more than once (first kept): {}",
                    plan.duplicates.len(),
                    plan.duplicates.join(", ")
                );
            }
            if !plan.unknown_templates.is_empty() {
                bail!(
                    "the mapping names templates that do not exist: {} (import them first)",
                    plan.unknown_templates.join(", ")
                );
            }
            if let Some(path) = csv {
                std::fs::write(&path, bulk::to_csv(&new))
                    .with_context(|| format!("write {}", path.display()))?;
                println!(
                    "written to {}: fill in device and parameters, then `skipper import`",
                    path.display()
                );
            }
        }
        Cmd::Step7 { .. } | Cmd::Aveva { .. } => unreachable!("handled above"),
        Cmd::Series {
            name,
            template,
            from,
            to,
            device,
            parent,
            params,
            comment,
        } => {
            if to < from {
                bail!("--to must be >= --from");
            }
            let mut p = BTreeMap::new();
            for kv in params {
                let (k, v) = kv
                    .split_once('=')
                    .with_context(|| format!("--param {kv}: expected key=value"))?;
                let sp = match v.split_once('+') {
                    Some((a, b))
                        if a.trim().parse::<i64>().is_ok() && b.trim().parse::<i64>().is_ok() =>
                    {
                        SeriesParam::Linear {
                            start: a.trim().parse()?,
                            step: b.trim().parse()?,
                        }
                    }
                    _ => SeriesParam::Fixed(v.to_string()),
                };
                p.insert(k.to_string(), sp);
            }
            let list = bulk::series(
                &name,
                &template,
                from..=to,
                parent.as_deref(),
                device.as_deref(),
                &p,
            );
            let saved = store
                .save(
                    &Changes {
                        instances: list,
                        ..Default::default()
                    },
                    &user,
                    comment.as_deref(),
                )
                .await?;
            report(&saved, audit.as_ref(), &user, comment.as_deref()).await;
        }
        Cmd::Delete { names, comment } => {
            let saved = store
                .save(
                    &Changes {
                        delete_instances: names,
                        ..Default::default()
                    },
                    &user,
                    comment.as_deref(),
                )
                .await?;
            report(&saved, audit.as_ref(), &user, comment.as_deref()).await;
        }
        Cmd::Validate => {
            let m = store.configured().await?;
            let r = Resolver::new(&m.templates, &m.instances)?;
            match r.validate() {
                Ok(()) => println!(
                    "OK: {} templates, {} instances, {} devices",
                    m.templates.len(),
                    m.instances.len(),
                    m.devices.len()
                ),
                Err(errs) => {
                    for e in &errs {
                        println!("- {e}");
                    }
                    bail!("{} problem(s)", errs.len());
                }
            }
        }
        Cmd::Tags => {
            let m = store.configured().await?;
            let r = Resolver::new(&m.templates, &m.instances)?;
            for t in r.all_tags()? {
                let addr = t
                    .address
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "-".into());
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    t.name,
                    t.device.as_deref().unwrap_or("-"),
                    addr,
                    t.scan_group,
                    if t.historize { "hist" } else { "" }
                );
            }
        }
        Cmd::Export { csv } => {
            let m = store.configured().await?;
            if csv {
                print!("{}", bulk::to_csv(&m.instances));
            } else {
                println!("{}", serde_json::to_string_pretty(&m)?);
            }
        }
        Cmd::Deploy {
            node,
            dry_run,
            comment,
        } => {
            let p = store
                .deploy(&node, &user, comment.as_deref(), dry_run)
                .await?;
            if !p.unversioned.is_empty() {
                bail!(
                    "objects changed without a version bump: {:?}",
                    p.unversioned
                );
            }
            for s in &p.steps {
                match s {
                    DeployStep::Add {
                        instance,
                        version,
                        tags,
                    } => println!("+ {instance} {version} ({tags} tags)"),
                    DeployStep::Change {
                        instance,
                        from,
                        to,
                        details,
                    } => println!("~ {instance} {from} -> {to}: {}", details.join("; ")),
                    DeployStep::Remove { instance, version } => println!("- {instance} {version}"),
                    DeployStep::Template { template, from, to } => match from {
                        Some(f) => println!("~ template {template} {f} -> {to}"),
                        None => println!("+ template {template} {to}"),
                    },
                }
            }
            if dry_run {
                println!("(dry run: {} change(s), nothing deployed)", p.steps.len());
            } else {
                println!("deployed {} change(s) to {node}", p.steps.len());
                if let Some(a) = &audit {
                    let e = AuditEvent::new(Category::Engineering, "deploy", &user)
                        .object(node.clone())
                        .details(serde_json::to_value(&p).unwrap_or_default());
                    let e = match &comment {
                        Some(c) => e.comment(c.clone()),
                        None => e,
                    };
                    a.record(&e).await?;
                }
            }
        }
        Cmd::History { kind, name } => {
            let k = match kind.as_str() {
                "template" | "t" => Kind::Template,
                "device" | "d" => Kind::Device,
                _ => Kind::Instance,
            };
            for v in store.history(k, &name).await? {
                println!(
                    "{}{}\t{}\t{}\t{}\t{}",
                    v.version,
                    if v.deleted { " (deleted)" } else { "" },
                    v.created_at.format("%Y-%m-%d %H:%M:%S"),
                    v.created_by,
                    v.comment.unwrap_or_default(),
                    v.details.join("; ")
                );
            }
        }
        Cmd::Running { node } => {
            let configured = store.configured().await?;
            for r in store.running(&node).await? {
                let conf = match r.kind {
                    Kind::Instance => configured
                        .instances
                        .iter()
                        .find(|i| i.name == r.name)
                        .map(|i| i.version.to_string()),
                    Kind::Template => configured
                        .templates
                        .iter()
                        .find(|t| t.name == r.name)
                        .map(|t| t.version.to_string()),
                    Kind::Device => None,
                }
                .unwrap_or_else(|| "-".into());
                let flag = if conf != r.version.to_string() {
                    "  (configured differs)"
                } else {
                    ""
                };
                println!(
                    "{}\t{}\trunning {}\tconfigured {}\tsince {}{flag}",
                    r.kind.as_str(),
                    r.name,
                    r.version,
                    conf,
                    r.since.format("%Y-%m-%d %H:%M:%S")
                );
            }
        }
    }
    Ok(())
}

async fn report(saved: &[Saved], audit: Option<&AuditLog>, user: &str, comment: Option<&str>) {
    if saved.is_empty() {
        println!("no changes");
        return;
    }
    let mut events = Vec::new();
    for s in saved {
        let from = s
            .from
            .as_ref()
            .map(|v| format!("{v} -> "))
            .unwrap_or_default();
        println!(
            "{} {} {}{}{}",
            s.kind.as_str(),
            s.name,
            from,
            s.to,
            if s.deleted { " (deleted)" } else { "" }
        );
        if audit.is_some() {
            let mut e = AuditEvent::new(
                Category::Engineering,
                if s.deleted { "delete" } else { "save" },
                user,
            )
            .object(s.name.clone())
            .attribute(s.kind.as_str())
            .change(
                s.from.as_ref().map(|v| serde_json::json!(v.to_string())),
                Some(serde_json::json!(s.to.to_string())),
            )
            .details(serde_json::json!({ "changes": s.details }));
            if let Some(c) = comment {
                e = e.comment(c);
            }
            events.push(e);
        }
    }
    if let Some(a) = audit {
        if let Err(err) = a.record_many(&events).await {
            eprintln!("warning: audit write failed: {err}");
        }
    }
    println!("{} object(s) saved", saved.len());
}

/// Read a file that may be in Windows-1252 (as STEP 7 writes them) or UTF-8.
fn read_text(path: &std::path::Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(match String::from_utf8(bytes) {
        Ok(s) => s,
        // Latin-1 is close enough to Windows-1252 for names and comments.
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    })
}

fn step7(
    sources: &[PathBuf],
    symbols: Option<&std::path::Path>,
    only: &[String],
    operands: bool,
    group: &str,
    csv: Option<&std::path::Path>,
) -> Result<()> {
    use skipper_step7::{symbols as sym, Source, Target};
    let symbols = match symbols {
        Some(p) => sym::parse(&read_text(p)?),
        None => Vec::new(),
    };
    let mut src = Source::default();
    for p in sources {
        src.add(&read_text(p)?)
            .with_context(|| format!("{}", p.display()))?;
    }
    let (dbs, problems) = skipper_step7::layouts(&src, &symbols);
    for p in &problems {
        eprintln!("warning: {p}");
    }
    let clean = |s: &str| s.replace([';', '\n', '\r'], " ");
    let mut out = String::from("name;address;group;comment\n");
    let mut count = 0usize;
    for db in &dbs {
        let norm = |x: &str| x.replace(' ', "").to_ascii_uppercase();
        let key = db.number.map(|n| format!("DB{n}"));
        if !only.is_empty()
            && !only
                .iter()
                .any(|o| norm(o) == norm(&db.name) || Some(norm(o)) == key)
        {
            continue;
        }
        if db.number.is_none() {
            continue;
        }
        eprintln!(
            "{} (DB {}): {} members, {} bytes",
            db.name,
            db.number.unwrap_or(0),
            db.members.len(),
            db.size
        );
        for m in &db.members {
            out.push_str(&format!(
                "{}.{};{};{group};{}\n",
                db.name,
                m.path,
                m.address,
                clean(&m.comment)
            ));
            count += 1;
        }
    }
    if operands {
        for s in &symbols {
            if let Target::Operand(a) = s.target() {
                out.push_str(&format!("{};{a};{group};{}\n", s.name, clean(&s.comment)));
                count += 1;
            }
        }
    }
    match csv {
        Some(p) => {
            std::fs::write(p, out).with_context(|| format!("write {}", p.display()))?;
            eprintln!("{count} tags written to {}", p.display());
        }
        None => print!("{out}"),
    }
    Ok(())
}

/// Units and control modules made by `--units`.
type StatusObjects = (
    Vec<skipper_model::Instance>,
    skipper_step7::control_modules::Conversion,
);

/// `skipper step7 --parameters`: the parameter DBs as a CSV, one line per parameter.
fn step7_parameters(
    sources: &[PathBuf],
    symbols: Option<&std::path::Path>,
    only: &[String],
    out: &std::path::Path,
    opts: &skipper_step7::units::Options,
    plc: Option<skipper_model::Device>,
    status: Option<&StatusObjects>,
) -> Result<()> {
    use skipper_step7::{params, symbols as sym, Source};
    let Some(symbols) = symbols else {
        bail!("--parameters needs --symbols (DB numbers)");
    };
    let symbols = sym::parse(&read_text(symbols)?);
    let mut src = Source::default();
    let mut values = HashMap::new();
    for p in sources {
        let text = read_text(p)?;
        src.add(&text).with_context(|| format!("{}", p.display()))?;
        values.extend(params::values(&text));
    }
    let (mut dbs, problems) = skipper_step7::layouts(&src, &symbols);
    for p in &problems {
        eprintln!("warning: {p}");
    }
    // The same DB may be in more than one source file.
    let mut seen = HashSet::new();
    dbs.retain(|d| seen.insert(d.name.clone()));
    let norm = |x: &str| x.replace(' ', "").to_ascii_uppercase();
    let list = params::list(&dbs, &values, |d| {
        if only.is_empty() {
            return params::is_parameter_db(&d.name);
        }
        let number = d.number.map(|n| format!("DB{n}"));
        only.iter()
            .any(|o| norm(o) == norm(&d.name) || Some(norm(o)) == number)
    });
    if out
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let mut lib = params::library(&list, opts, |db, object| {
            let (units, modules) = status?;
            params::status_object(units, modules, db, object)
        });
        lib.devices.extend(plc);
        let json = serde_json::to_string_pretty(&lib).context("serialize")?;
        std::fs::write(out, json).with_context(|| format!("write {}", out.display()))?;
        println!(
            "{} objects on {} templates written to {} (load with `skipper import`)",
            lib.instances.len(),
            lib.templates.len(),
            out.display()
        );
        if status.is_some() {
            let loose: Vec<_> = lib
                .instances
                .iter()
                .filter(|i| i.parent == opts.area)
                .map(|i| i.name.as_str())
                .collect();
            println!(
                "  {} under the object of the same device or unit; load the --units file first",
                lib.instances.len() - loose.len()
            );
            if !loose.is_empty() {
                println!("  without such an object: {}", loose.join(", "));
            }
        }
        return Ok(());
    }
    let clean = |s: &str| s.replace([';', '\n', '\r'], " ");
    let mut csv = String::from("object;parameter;value;unit;kind;type;address;db;description\n");
    for p in &list {
        csv.push_str(&format!(
            "{};{};{};{};{};{};{};{};{}\n",
            p.object,
            p.name,
            clean(p.value.as_deref().unwrap_or("")),
            clean(&p.unit),
            if p.counter { "counter" } else { "parameter" },
            p.data_type,
            p.address,
            p.db,
            clean(&p.description)
        ));
    }
    std::fs::write(out, csv).with_context(|| format!("write {}", out.display()))?;
    let objects: HashSet<_> = list.iter().map(|p| &p.object).collect();
    println!(
        "{} parameters and {} counters of {} objects written to {}",
        list.iter().filter(|p| !p.counter).count(),
        list.iter().filter(|p| p.counter).count(),
        objects.len(),
        out.display()
    );
    let missing = list.iter().filter(|p| p.value.is_none()).count();
    if missing > 0 {
        println!("  without a value in the source: {missing}");
    }
    Ok(())
}

/// Per kind of control module: how many objects, and what was left out.
fn print_control_modules(report: &[skipper_step7::control_modules::KindReport]) {
    for k in report {
        if k.db_missing {
            println!("  {}: status DB {} not in the sources", k.template, k.db);
            continue;
        }
        print!("  {}: {} objects from {}", k.template, k.objects, k.db);
        if !k.spares.is_empty() {
            print!(", {} spare structs skipped", k.spares.len());
        }
        if !k.renamed.is_empty() {
            print!(
                ", tag already used by another kind: {}",
                k.renamed.join(", ")
            );
        }
        if !k.incomplete.is_empty() {
            print!(", incomplete: {}", k.incomplete.join(", "));
        }
        println!();
    }
}

/// `skipper step7 --units`: tanks, lines and transfers as a library JSON.
fn step7_units(
    sources: &[PathBuf],
    symbols: Option<&std::path::Path>,
    out: &std::path::Path,
    device: &str,
    area: Option<&str>,
    plc: Option<skipper_model::Device>,
) -> Result<StatusObjects> {
    use skipper_step7::{symbols as sym, units, Source};
    let Some(symbols) = symbols else {
        bail!("--units needs --symbols (DB numbers and xfer FB names)");
    };
    let symbols = sym::parse(&read_text(symbols)?);
    let mut src = Source::default();
    let mut conditions = skipper_step7::unit_phases::conditions::Conditions::default();
    for p in sources {
        let text = read_text(p)?;
        src.add(&text).with_context(|| format!("{}", p.display()))?;
        conditions.scan(&text);
    }
    let (dbs, problems) = skipper_step7::layouts(&src, &symbols);
    for p in &problems {
        eprintln!("warning: {p}");
    }
    let opts = units::Options {
        device: device.to_string(),
        area: area.map(str::to_string),
    };
    let mut conv = units::convert(&dbs, &symbols, &opts);
    conv.devices.extend(plc.map(|mut d| {
        d.scan_groups
            .insert(skipper_step7::unit_phases::CONDITION_GROUP.into(), 2000);
        d
    }));
    let (phases, steps) = skipper_step7::unit_phases::extend(&mut conv, &dbs, &conditions, &opts);
    conv.step_texts = steps;
    let units = conv.instances.clone();
    let mut cms = skipper_step7::control_modules::convert(&dbs, &opts);
    conv.templates.append(&mut cms.templates);
    conv.instances.append(&mut cms.instances);
    let r = &conv.report;
    println!(
        "{} tanks, {} lines ({} with a DB layout), {} transfers",
        r.tanks, r.lines, r.lines_with_layout, r.xfers
    );
    if r.lines > r.lines_with_layout {
        println!(
            "  lines without a DB in the sources (no addresses yet): {}",
            r.lines - r.lines_with_layout
        );
    }
    if !r.unknown_lines.is_empty() {
        println!(
            "  lines without a DB symbol: {}",
            r.unknown_lines.join(", ")
        );
    }
    if !r.xfers_without_fb.is_empty() {
        println!(
            "  spare xfer structs without an FB (skipped): {}",
            r.xfers_without_fb.join(", ")
        );
    }
    if !r.overridden.is_empty() {
        println!(
            "  units with a different DB layout (I/O overrides): {}",
            r.overridden.join(", ")
        );
    }
    if !r.disconnected.is_empty() {
        println!(
            "  attributes the DB does not have: {}",
            r.disconnected.len()
        );
    }
    print_unit_phases(&phases, conv.step_texts.len());
    print_control_modules(&cms.report);
    let json = serde_json::to_string_pretty(&conv).context("serialize")?;
    std::fs::write(out, json).with_context(|| format!("write {}", out.display()))?;
    println!("written to {} (load with `skipper import`)", out.display());
    Ok((units, cms))
}

fn print_unit_phases(r: &skipper_step7::unit_phases::Report, step_texts: usize) {
    println!(
        "{} units with recipes, {} phases, {} CIP circuits, {} interlocks and running faults, {step_texts} step and condition texts",
        r.units, r.phases, r.cip, r.conditions
    );
    if !r.without_conditions.is_empty() {
        println!(
            "  phases and transfers without interlock texts in the sources: {}",
            r.without_conditions.len()
        );
    }
}

fn aveva(
    files: &[PathBuf],
    options: Option<&std::path::Path>,
    out: Option<&std::path::Path>,
    report: Option<&std::path::Path>,
) -> Result<()> {
    let mut contents = Vec::new();
    for f in files {
        contents.push(std::fs::read(f).with_context(|| format!("read {}", f.display()))?);
    }
    let refs: Vec<&[u8]> = contents.iter().map(Vec::as_slice).collect();
    let dump = skipper_aveva::parse_many(&refs)?;
    let opts: skipper_aveva::Options = match options {
        Some(p) => serde_json::from_str(
            &std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?,
        )
        .context("options JSON")?,
        None => Default::default(),
    };
    let conv = skipper_aveva::convert(&dump, &opts);
    let r = &conv.report;
    println!(
        "{} templates, {} objects, {} PLCs",
        conv.templates.len(),
        conv.instances.len(),
        conv.devices.len()
    );
    for t in &r.templates {
        println!(
            "  {} -> {} ({}): {} objects, {} attributes ({} I/O{}), {} overrides, {} with alarms, {} scripts not converted",
            t.aveva,
            t.skipper,
            t.level.map(|l| l.as_str()).unwrap_or("?"),
            t.instances,
            t.attributes,
            t.io_attributes,
            if t.io_pattern { ", address pattern db/base" } else { "" },
            t.overrides,
            t.alarms,
            t.scripts.len()
        );
        if !t.unmapped_columns.is_empty() {
            println!("    not imported: {}", t.unmapped_columns.join(", "));
        }
        for n in &t.notes {
            println!("    note: {n}");
        }
        if !t.scripts_without_code.is_empty() {
            println!(
                "    scripts without code in the dump: {}",
                t.scripts_without_code.join(", ")
            );
        }
        if t.scripts_from_templates > 0 {
            println!(
                "    code of {} locked script(s) taken from templates.json",
                t.scripts_from_templates
            );
        }
        for s in &t.skipped_attributes {
            println!("    skipped: {s}");
        }
    }
    for d in &r.di_objects {
        println!(
            "  DI object {} -> PLC {} ({} objects, scan groups: {})",
            d.name,
            d.device,
            d.instances,
            d.scan_groups
                .iter()
                .map(|g| match d.scan_rates.get(g) {
                    Some(ms) => format!("{g} {ms} ms"),
                    None => g.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        );
        if let Some(b) = &d.backup {
            println!(
                "    redundant: primary {}, backup {b}; Skipper reads one address",
                d.primary.as_deref().unwrap_or("-")
            );
        }
    }
    for t in &r.sql_tables {
        println!(
            "  {} writes to SQL Server table {} in {} (login not copied){}",
            t.object,
            t.table,
            t.database,
            if t.appended_by.is_empty() {
                String::new()
            } else {
                format!(", a row added by {}", t.appended_by.join(", "))
            }
        );
        println!("    {}", t.statement);
        if !t.other_commands.is_empty() {
            println!(
                "    also uses (not converted): {}",
                t.other_commands.join(", ")
            );
        }
    }
    println!(
        "  names: {} follow the plant convention, {} do not, {} contained objects",
        r.tag_convention_ok, r.tag_convention_other_count, r.contained
    );
    if !r.step_texts.is_empty() {
        let scopes: std::collections::BTreeSet<&str> =
            r.step_texts.iter().map(|t| t.scope.as_str()).collect();
        println!(
            "  step texts: {} for {} templates/objects (in the report; /eng imports them)",
            r.step_texts.len(),
            scopes.len()
        );
    }
    if !r.templates_without_instances.is_empty() {
        println!(
            "  templates without instances (not imported): {}",
            r.templates_without_instances.join(", ")
        );
    }
    for m in &r.same_plc {
        println!(
            "  probably one PLC `{}` (map them in --options devices): {}",
            m.name,
            m.templates.join(", ")
        );
    }
    for m in &r.merge_suggestions {
        println!(
            "  same attributes, could be one template `{}`: {}",
            m.name,
            m.templates.join(", ")
        );
    }
    for w in &r.warnings {
        println!("  ! {w}");
    }
    let changes = serde_json::json!({
        "templates": conv.templates, "devices": conv.devices, "instances": conv.instances,
    });
    let text = serde_json::to_string_pretty(&changes)?;
    match out {
        Some(p) => {
            std::fs::write(p, text).with_context(|| format!("write {}", p.display()))?;
            println!(
                "written to {}: check, then `skipper import {}`",
                p.display(),
                p.display()
            );
        }
        None => println!("(use --out to write the result)"),
    }
    if let Some(p) = report {
        std::fs::write(p, serde_json::to_string_pretty(r)?)
            .with_context(|| format!("write {}", p.display()))?;
    }
    Ok(())
}
