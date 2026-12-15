use anyhow::{bail, Result};
use cameo5a::{job, protocol, svg};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Drive a Silhouette CAMEO 5 Alpha over Bluetooth LE")]
struct Cli {
    /// Print every BLE write/notification as hex
    #[arg(short, long, global = true)]
    verbose: bool,
    /// Only connect to a device whose name contains this
    #[arg(long, global = true)]
    name: Option<String>,
    /// Seconds to scan for the machine
    #[arg(long, global = true, default_value_t = 10)]
    scan: u64,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Identify, tool, status and position (read-only)
    Info,
    /// Print the machine status
    Status,
    /// Stop/cancel the current job (ESC 09 twice)
    Stop,
    /// Cut every path outline in an SVG (units honoured; origin = mat top-left)
    Cut {
        svg: PathBuf,
        #[command(flatten)]
        settings: job::Settings,
        /// Shift the design right by this many mm
        #[arg(long, default_value_t = 0.0)]
        x: f64,
        /// Shift the design down by this many mm
        #[arg(long, default_value_t = 0.0)]
        y: f64,
        /// Curve flattening tolerance in mm
        #[arg(long, default_value_t = 0.05)]
        tolerance: f64,
        /// Print the exact BLE writes instead of connecting
        #[arg(long)]
        dry_run: bool,
        /// Actually cut (without this, only a dry run is allowed)
        #[arg(long)]
        yes: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Cmd::Cut { svg: path, settings, x, y, tolerance, dry_run, yes } = &cli.cmd {
        let contours = svg::load(path, *tolerance, (*x, *y))?;
        let points: usize = contours.iter().map(Vec::len).sum();
        let j = job::build(settings, &contours)?;
        let (w, h) = settings.mat.area_mm();
        eprintln!("{} contours, {points} points, mat {w:.1}x{h:.1} mm", contours.len());
        if *dry_run || !*yes {
            print_dry_run(&j)?;
            if !*dry_run {
                eprintln!("\n(dry run — add --yes to send this to the machine)");
            }
            return Ok(());
        }
        return run_ble(&cli, Some(j));
    }
    run_ble(&cli, None)
}

fn print_dry_run(j: &job::Job) -> Result<()> {
    println!("# checks: ESC 05 -> expect 0 | ESC 15 -> tool | ESC 05 -> expect 0");
    for (label, cmds) in [("header", &j.header), ("unit check", &vec!["U".to_string()]), ("job", &j.body)] {
        println!("# {label}");
        for (i, batch) in protocol::pack(cmds)?.iter().enumerate() {
            println!("#  batch {i} ({} bytes)", batch.iter().map(Vec::len).sum::<usize>());
            for w in batch {
                println!("{}", protocol::hex(w));
            }
        }
    }
    Ok(())
}

#[cfg(not(feature = "ble"))]
fn run_ble(_: &Cli, _: Option<job::Job>) -> Result<()> {
    bail!("built without the `ble` feature")
}

#[cfg(feature = "ble")]
#[tokio::main]
async fn run_ble(cli: &Cli, job: Option<job::Job>) -> Result<()> {
    use cameo5a::ble::Cutter;
    use protocol::{parse_numbers, tool_name, Esc, Status};
    use std::time::Duration;

    let mut c = Cutter::connect(cli.name.as_deref(), cli.scan, cli.verbose).await?;
    let result = async {
        match &cli.cmd {
            Cmd::Status => println!("{:?}", c.status().await?),
            Cmd::Stop => {
                c.stop().await?;
                println!("stop sent");
            }
            Cmd::Info => {
                let id = c.query("FG").await?;
                println!("model:    {}", String::from_utf8_lossy(&id).trim_end_matches('\x03').trim());
                let tools = parse_numbers(&c.esc_query(Esc::Tool).await?);
                for (i, t) in tools.iter().enumerate() {
                    println!("holder {}: {}", i + 1, tool_name(*t));
                }
                println!("status:   {:?}", c.status().await?);
                println!("position: {:?}", parse_numbers(&c.query("G").await?));
            }
            Cmd::Cut { settings, .. } => {
                let j = job.expect("job built");
                c.wait_ready(Duration::from_secs(5)).await?;
                let tools = parse_numbers(&c.esc_query(Esc::Tool).await?);
                let t1 = tools.first().copied().unwrap_or(0);
                eprintln!("holder 1: {}", tool_name(t1));
                if t1 != 2 {
                    bail!("expected the AutoBlade in holder 1 (TF depth applies to it)");
                }
                c.wait_ready(Duration::from_secs(5)).await?;
                c.send(&j.header, false).await?;
                let u = parse_numbers(&c.query("U").await?);
                if let Some((a, b)) = settings.mat.expected_u() {
                    if u != [a, b] {
                        bail!("unit check: got {u:?}, expected [{a}, {b}] — is the right mat loaded?");
                    }
                } else {
                    eprintln!("unit check: {u:?}");
                }
                let ctrl_c = tokio::signal::ctrl_c();
                tokio::select! {
                    r = c.send(&j.body, true) => r?,
                    _ = ctrl_c => {
                        eprintln!("interrupted — stopping");
                        c.stop().await?;
                        bail!("cancelled");
                    }
                }
                println!("done: {:?}", c.status().await.unwrap_or(Status::Unknown(0)));
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    c.disconnect().await.ok();
    result
}
