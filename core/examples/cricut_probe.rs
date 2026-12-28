//! Read-only check of a Cricut Maker: `cricut_probe` lists paired machines,
//! `cricut_probe AA:BB:CC:DD:EE:FF` connects and asks for the status.
//! It never draws, cuts or moves the mat.
use cameo5a::cricut::{self, Cutter};

fn main() -> anyhow::Result<()> {
    if cricut::bridge() { return Ok(()); }
    let Some(id) = std::env::args().nth(1) else {
        let found = cricut::paired()?;
        for d in &found { println!("{}  {}", d.id, d.name); }
        println!("{} paired Cricut Maker(s)", found.len());
        return Ok(());
    };
    let key = std::env::var("CRICUT_KEY").ok().map(|k| cricut::Key::parse(&k)).transpose()?;
    let mut cutter = Cutter::connect(&id, key.as_ref())?;
    println!("connected, session key {}", if cutter.can_cut() { "accepted" } else { "not used" });
    println!("status {:?}", cutter.status()?);
    Ok(())
}
