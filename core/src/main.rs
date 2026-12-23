use anyhow::Result;
use cameo5a::{job, protocol, svg};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

mod reports;

#[derive(Parser)]
#[command(version, about = "Silhouette cutter tools")]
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
    /// Experimental. Inspect a CAMEO 2 over USB or preview a job without moving the cutter
    #[cfg(feature = "usb")]
    #[command(subcommand)]
    Usb(Usb),
    /// Identify, tool, status and position (read-only)
    Info,
    /// Experimental. Select the mat profile and report the Alpha's replies without cutting
    #[cfg(feature = "ble")]
    MatReport {
        #[arg(long, value_enum)]
        mat: job::Mat,
    },
    /// Experimental. Compare two saved Alpha mat reports offline
    #[command(subcommand)]
    CompareReports(reports::Comparison),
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

#[cfg(feature = "usb")]
#[derive(Subcommand)]
enum Usb {
    /// List the exact IDs available for the status command
    List,
    /// Check firmware and readiness without sending a job
    Status { id: String },
    /// Print the job bytes offline. Blade depth is set on the tool.
    Preview {
        svg: PathBuf,
        #[arg(long, value_enum, default_value = "12x12")]
        mat: job::Mat,
        #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=10))]
        speed: u8,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=33))]
        force: u8,
        #[arg(long, default_value_t = 1.0)]
        overlap: f64,
    },
}

#[cfg(feature = "usb")]
fn inspect_usb(command: &Usb) -> Result<()> {
    use cameo5a::usb;
    match command {
        Usb::List => {
            let devices = usb::discover()?;
            if devices.is_empty() {
                eprintln!("No CAMEO 2 found on USB.");
            }
            for device in devices {
                println!("{}\tCAMEO 2 · {}", device.id, device.label);
            }
        }
        Usb::Status { id } => {
            let mut cutter = usb::Cutter::connect(id)?;
            let status = cutter.status()?;
            println!("{} · {status:?} (check mat and blade manually)", cutter.model());
        }
        Usb::Preview { svg, mat, speed, force, overlap } => {
            let settings = job::Settings {
                mat: *mat, speed: *speed, force: *force, overlap: *overlap,
                offset: 18, accel: 3, depth: 1,
            };
            let contours = svg::load(svg, 0.05, (0., 0.))?;
            for write in usb::build(&settings, &contours)? {
                println!("{}", protocol::hex(&write));
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Cmd::CompareReports(check) = &cli.cmd {
        return check.run();
    }
    #[cfg(feature = "usb")]
    if let Cmd::Usb(command) = &cli.cmd {
        return inspect_usb(command);
    }
    if let Cmd::Cut { svg: path, settings, x, y, tolerance, dry_run, yes } = &cli.cmd {
        if settings.mat.expected_u().is_none() {
            eprintln!("Experimental 12x24 mat. The cutter's unit reply is logged without verification.");
        }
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

    let name = cli.name.as_deref().or(match cli.cmd {
        Cmd::MatReport { .. } => Some("CAMEO 5 ALPHA"),
        _ => None,
    });
    let mut c = Cutter::connect(name, cli.scan, cli.verbose).await?;
    let result = async {
        match &cli.cmd {
            #[cfg(feature = "usb")]
            Cmd::Usb(_) => unreachable!("USB commands use a separate transport"),
            Cmd::CompareReports(_) => unreachable!("report comparison runs offline"),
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
            Cmd::MatReport { mat } => {
                let report = c.report_mat(*mat).await?;
                let profile = match mat {
                    job::Mat::M12x12 => "12x12",
                    job::Mat::M12x24 => "12x24",
                };
                println!("# Experimental Alpha diagnostics");
                println!("model:       {}", report.model);
                println!("mat profile: {profile}");
                println!("U bytes:     {}", protocol::hex(&report.units));
                println!("tool bytes:  {}", protocol::hex(&report.holders));
                match protocol::parse_mat_units(&report.units) {
                    Ok((feed, carriage)) => {
                        println!("U units:     {feed}, {carriage} (feed, carriage)");
                        match mat.expected_u() {
                            Some(expected) if expected == (feed, carriage) => println!("unit check:  matches {profile}"),
                            Some((a, b)) => println!("unit check:  expected {a}, {b} for {profile}"),
                            None => println!("unit check:  awaiting a hardware baseline for {profile}"),
                        }
                    }
                    Err(reason) => println!("unit check:  {reason}"),
                }
                match protocol::parse_holders(&report.holders) {
                    Ok(holders) => for (i, code) in holders.into_iter().enumerate() {
                        println!("holder {}:    {code} ({})", i + 1, tool_name(code));
                    },
                    Err(reason) => println!("tool reply:  {reason}"),
                }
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
