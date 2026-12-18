//! Passive enumeration for the machine picker. The cutter's name is only a
//! label. The app still checks the FG response when it opens a connection.

use super::{bounded, matches_name, open_adapter, protocol, uuid};
use anyhow::Result;
use btleplug::api::{Central, Peripheral as _, PeripheralProperties, ScanFilter};
use futures::future::join_all;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Pass this host-local identifier unchanged to [`super::Cutter::connect_id`].
    pub id: String,
    pub name: String,
}

/// Collect the entire scan window without opening a connection or sending
/// any commands. On macOS include a remembered cutter and already connected
/// cutters, which need not advertise. A candidate may still be offline.
pub async fn discover(scan_secs: u64, preferred: Option<&str>) -> Result<Vec<Device>> {
    let adapter = open_adapter().await?;
    let mut found = BTreeMap::new();
    #[cfg(not(target_os = "macos"))]
    let _ = preferred;
    #[cfg(target_os = "macos")]
    for dev in super::known_cutters(&adapter, preferred).await.unwrap_or_default() {
        found.insert(dev.id().to_string(), "CAMEO".to_owned());
    }

    bounded(Duration::from_secs(10), "starting the scan", adapter.start_scan(ScanFilter::default())).await??;
    sleep(Duration::from_secs(scan_secs)).await;
    let devices = bounded(Duration::from_secs(5), "listing devices", adapter.peripherals()).await;
    timeout(Duration::from_secs(3), adapter.stop_scan()).await.ok();
    // Read in parallel so an unresponsive neighbour can't delay the entire
    // picker by two seconds per device. CoreBluetooth also lists retrieved
    // peripherals here, so an advertisement can fill in a missing name.
    let replies = join_all(devices??.into_iter().map(|dev| async move {
        let Ok(Ok(Some(props))) = timeout(Duration::from_secs(2), dev.properties()).await else { return None };
        Some((dev.id().to_string(), props))
    }))
    .await;
    for (id, props) in replies.into_iter().flatten() {
        record(&mut found, id, props);
    }
    Ok(found.into_iter().map(|(id, name)| Device { id, name }).collect())
}

fn record(found: &mut BTreeMap<String, String>, id: String, props: PeripheralProperties) {
    let local = props.local_name.as_deref();
    let advertised = props.advertisement_name.as_deref();
    // BlueZ can also report the classic BR/EDR identity of a dual-mode
    // cutter. A Class of Device without the BLE service isn't a second cutter.
    if !found.contains_key(&id)
        && !props.services.contains(&uuid(protocol::SERVICE))
        && (props.class.is_some() || !matches_name(None, local, advertised))
    {
        return;
    }
    let name = [local, advertised].into_iter().flatten().map(str::trim).find(|s| !s.is_empty());
    match name {
        Some(name) => {
            found.insert(id, name.to_owned());
        }
        None => {
            found.entry(id).or_insert_with(|| "CAMEO".to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ble::{matches_id, Cutter};

    #[test]
    fn identical_names_stay_distinct_and_repeated_reports_update_by_id() {
        let mut found = BTreeMap::new();
        for id in ["a", "b", "a"] {
            record(
                &mut found,
                id.into(),
                PeripheralProperties { advertisement_name: Some("CAMEO 5 ALPHA".into()), ..Default::default() },
            );
        }
        assert_eq!(found.len(), 2);
        assert_eq!(found["a"], found["b"]);
        record(
            &mut found,
            "b".into(),
            PeripheralProperties { local_name: Some("Workshop".into()), ..Default::default() },
        );
        assert_eq!(found["a"], "CAMEO 5 ALPHA");
        assert_eq!(found["b"], "Workshop");
    }

    #[test]
    fn service_only_advertisements_count_but_neighbours_and_classic_radios_do_not() {
        let mut found = BTreeMap::new();
        record(
            &mut found,
            "other".into(),
            PeripheralProperties { local_name: Some("Headphones".into()), ..Default::default() },
        );
        let mut props = PeripheralProperties {
            local_name: Some("CAMEO 5 ALPHA".into()),
            class: Some(0x0600),
            ..Default::default()
        };
        record(&mut found, "classic".into(), props.clone());
        props.local_name = None;
        props.services.push(uuid(protocol::SERVICE));
        record(&mut found, "ble".into(), props);
        assert_eq!(found, BTreeMap::from([("ble".into(), "CAMEO".into())]));
    }

    #[tokio::test]
    async fn a_missing_or_partial_id_never_selects_another_cutter() {
        let ids = ["device-1", "device-10"];
        let select = |wanted: &str| ids.into_iter().filter(|id| matches_id(Some(wanted), id)).collect::<Vec<_>>();
        assert_eq!(select("device-1"), ["device-1"]);
        assert!(select("device").is_empty());
        assert!(select("device-2").is_empty());
        assert!(Cutter::connect_id(" ", 10, false).await.is_err());
    }
}
