use anyhow::Result;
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
    anyhow::bail!("built without the `ble` feature")
}

#[cfg(feature = "ble")]
#[tokio::main]
async fn run_ble(cli: &Cli, job: Option<job::Job>) -> Result<()> {
    use cameo5a::ble::{Cutter, Progress};
    use protocol::{parse_numbers, tool_name, Esc, Status};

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
                let cancel = c.cancel.clone();
                tokio::spawn(async move {
                    if tokio::signal::ctrl_c().await.is_ok() {
                        eprintln!("interrupted — stopping");
                        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                });
                c.run_job(&j, settings.mat, &mut |p| match p {
                    Progress::Batch { done, total } => eprintln!("batch {done}/{total} done"),
                    Progress::ReadingMarks => eprintln!("reading registration marks"),
                    Progress::MarksRead => eprintln!("registration marks found"),
                    Progress::Paused => eprintln!("machine paused — resume on the machine, or Ctrl-C to stop"),
                    Progress::Resumed => eprintln!("resumed"),
                })
                .await?;
                println!("done: {:?}", c.status().await.unwrap_or(Status::Unknown(0)));
            }
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    c.disconnect().await.ok();
    result
}
