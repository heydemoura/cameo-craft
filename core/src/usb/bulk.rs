//! Device discovery and blocking, bidirectional USB transfers.

use super::Wire;
use anyhow::{ensure, Context, Result};
use nusb::transfer::{Bulk, In, Out, TransferError};
use nusb::{DeviceInfo, Endpoint, MaybeFuture};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;

const CAMEO_2: (u16, u16) = (0x0b4d, 0x112b);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Opaque, session-local. Re-enumerate after unplugging.
    pub id: String,
    pub label: String,
}

fn describe(d: &DeviceInfo) -> Device {
    // Addresses are recycled. Include physical topology, OS instance and
    // cached serial as well, even for a pair with identical product strings.
    let mut key = DefaultHasher::new();
    (
        d.id(),
        d.bus_id(),
        d.device_address(),
        d.port_chain(),
        d.serial_number(),
    )
        .hash(&mut key);
    let id = format!("{:016x}", key.finish());
    // On Windows the bus ID is a full PCI path.
    let bus = if d.bus_id().is_empty() || d.bus_id().len() > 8 {
        &id[..6]
    } else {
        d.bus_id()
    };
    let mut label = format!("USB {bus}:{}", d.device_address());
    if let Some(s) = d.serial_number().map(str::trim).filter(|s| !s.is_empty()) {
        label.push_str(" · ");
        label.extend(s.chars().filter(char::is_ascii_graphic).take(16));
    }
    Device { id, label }
}

fn candidates() -> Result<impl Iterator<Item = DeviceInfo>> {
    Ok(nusb::list_devices()
        .wait()
        .context("Listing USB devices")?
        .filter(|d| (d.vendor_id(), d.product_id()) == CAMEO_2))
}

/// Enumerate CAMEO 2 devices without opening an interface or sending a byte.
pub fn discover() -> Result<Vec<Device>> {
    let mut devices: Vec<_> = candidates()?.map(|d| describe(&d)).collect();
    devices.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(devices)
}

pub(super) struct Port {
    input: Endpoint<Bulk, In>,
    output: Endpoint<Bulk, Out>,
}

impl Port {
    pub fn open(id: &str) -> Result<Self> {
        let mut devices = candidates()?.filter(|d| describe(d).id == id);
        let info = devices
            .next()
            .context("CAMEO 2 disconnected. Refresh the machine list")?;
        ensure!(devices.next().is_none(), "Ambiguous CAMEO 2 USB identity");
        let help = if cfg!(windows) {
            "CAMEO 2 needs WinUSB access. Close other cutter apps and check the USB driver"
        } else {
            "Close other cutter apps and check USB permissions for CAMEO 2"
        };
        let device = info.open().wait().context(help)?;
        let descriptor = device.device_descriptor();
        ensure!(
            (descriptor.vendor_id(), descriptor.product_id()) == CAMEO_2,
            "USB device changed"
        );
        // Recheck the identity after opening, before detaching any driver.
        ensure!(
            candidates()?.any(|d| describe(&d).id == id),
            "USB device changed"
        );
        // Detach usblp on Linux. nusb reattaches it when the endpoints drop.
        let interface = device.detach_and_claim_interface(0).wait().context(help)?;
        ensure!(
            interface.descriptor().is_some_and(|d| d.class() == 7),
            "Expected a printer interface"
        );
        // nusb checks both direction and bulk type against the active descriptors.
        Ok(Self {
            input: interface.endpoint(0x82)?,
            output: interface.endpoint(0x01)?,
        })
    }
}

impl Wire for Port {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        let sent = self
            .output
            .transfer_blocking(bytes.to_vec().into(), Duration::from_secs(30));
        sent.status.context("Writing to CAMEO 2")?;
        Ok(sent.actual_len)
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let buffer = self.input.allocate(self.input.max_packet_size());
        let read = self.input.transfer_blocking(buffer, timeout);
        if read.status == Err(TransferError::Cancelled) && read.actual_len == 0 {
            return Ok(None);
        }
        Ok(Some(
            read.into_result()
                .context("Reading CAMEO 2 reply")?
                .to_vec(),
        ))
    }
}
