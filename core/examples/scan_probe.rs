use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
use std::time::Duration;
#[tokio::main]
async fn main() {
    println!("creating manager…");
    let manager = btleplug::platform::Manager::new().await.unwrap();
    println!("manager ok");
    let adapters = manager.adapters().await.unwrap();
    println!("adapters: {}", adapters.len());
    let a = &adapters[0];
    a.start_scan(ScanFilter::default()).await.unwrap();
    println!("scanning…");
    tokio::time::sleep(Duration::from_secs(5)).await;
    for p in a.peripherals().await.unwrap() {
        if let Ok(Some(props)) = p.properties().await {
            if let Some(n) = props.local_name {
                if n.to_uppercase().contains("CAMEO") {
                    println!("FOUND {n}");
                }
            }
        }
    }
    println!("done");
}
