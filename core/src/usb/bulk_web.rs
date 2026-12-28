//! The browser build has no USB link: CAMEO 2 transfers block a thread, and a
//! page has none to spare.

use super::Wire;
use anyhow::{bail, Result};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub label: String,
}

pub fn discover() -> Result<Vec<Device>> {
    Ok(vec![])
}

pub(super) enum Port {}

impl Port {
    pub fn open(_: &str) -> Result<Self> {
        bail!("CAMEO 2 needs the desktop app.")
    }
}

impl Wire for Port {
    fn write(&mut self, _: &[u8]) -> Result<usize> {
        match *self {}
    }

    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>> {
        match *self {}
    }
}
