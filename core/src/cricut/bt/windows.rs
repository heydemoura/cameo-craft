//! Windows: the remembered device list and a Winsock RFCOMM socket.

use super::*;
use anyhow::{bail, ensure};
use std::io::Error;
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice, AF_BTH, BLUETOOTH_DEVICE_INFO,
    BLUETOOTH_DEVICE_SEARCH_PARAMS, BTHPROTO_RFCOMM, SOCKADDR_BTH,
};
use windows_sys::Win32::Networking::WinSock::{
    closesocket, connect, recv, send, setsockopt, socket, WSACleanup, WSAGetLastError, WSAStartup, INVALID_SOCKET,
    SOCKET, SOCK_STREAM, SOL_SOCKET, SO_RCVTIMEO, SO_SNDTIMEO, WSADATA, WSAEADDRINUSE, WSAETIMEDOUT,
    WSAEHOSTDOWN, WSAEHOSTUNREACH, WSAENETUNREACH,
};

fn address_of(n: u64) -> [u8; 6] {
    let b = n.to_be_bytes();
    [b[2], b[3], b[4], b[5], b[6], b[7]]
}

pub fn paired() -> Result<Vec<Device>> {
    // SAFETY: plain C structures whose sizes are set as the API requires. The
    // search handle is closed after the last use.
    unsafe {
        let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: 1,
            fReturnRemembered: 1,
            ..std::mem::zeroed()
        };
        let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
        info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
        let find = BluetoothFindFirstDevice(&search, &mut info);
        // No radio and no devices look the same here.
        if find.is_null() { return Ok(vec![]); }
        let mut found = vec![];
        loop {
            if info.fAuthenticated != 0 {
                let name = info.szName;
                let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                found.push(Device { id: text(address_of(info.Address.Anonymous.ullLong)), name: String::from_utf16_lossy(&name[..end]) });
            }
            if BluetoothFindNextDevice(find, &mut info) == 0 { break; }
        }
        BluetoothFindDeviceClose(find);
        Ok(found)
    }
}

/// Looks the serial port up by service, so any channel works.
pub fn open(address: [u8; 6]) -> Result<Box<dyn Wire>> {
    // SAFETY: Winsock is started before use and stopped when `Socket` drops.
    unsafe {
        let mut data: WSADATA = std::mem::zeroed();
        ensure!(WSAStartup(0x0202, &mut data) == 0, "Windows couldn't start its network service.");
        let handle = socket(i32::from(AF_BTH), SOCK_STREAM, BTHPROTO_RFCOMM as i32);
        if handle == INVALID_SOCKET {
            WSACleanup();
            bail!("Bluetooth is off or missing.");
        }
        let link = Socket(handle);
        let mut full = [0; 8];
        full[2..].copy_from_slice(&address);
        let target = SOCKADDR_BTH {
            addressFamily: AF_BTH,
            btAddr: u64::from_be_bytes(full),
            serviceClassId: GUID::from_u128(((SERIAL_PORT as u128) << 96) | 0x0000_1000_8000_00805f9b34fb),
            port: 0,
        };
        if connect(handle, (&raw const target).cast(), size_of::<SOCKADDR_BTH>() as i32) != 0 {
            match WSAGetLastError() {
                WSAETIMEDOUT | WSAEHOSTDOWN | WSAEHOSTUNREACH | WSAENETUNREACH => {
                    bail!("The machine is out of reach. Turn it on and move closer.")
                }
                WSAEADDRINUSE => bail!("The machine is in use by another app."),
                code => return Err(Error::from_raw_os_error(code)).context("Bluetooth couldn't open the machine"),
            }
        }
        link.limit(SO_SNDTIMEO, Duration::from_secs(5))?;
        Ok(Box::new(link))
    }
}

struct Socket(SOCKET);

impl Socket {
    fn limit(&self, option: i32, time: Duration) -> Result<()> {
        // Zero would mean forever.
        let ms = time.as_millis().clamp(1, u128::from(u32::MAX)) as u32;
        // SAFETY: the option takes one DWORD, copied during the call.
        let result = unsafe { setsockopt(self.0, SOL_SOCKET, option, (&raw const ms).cast(), size_of::<u32>() as i32) };
        ensure!(result == 0, "Lost the Bluetooth connection");
        Ok(())
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        // SAFETY: this value owns the socket and one WSAStartup.
        unsafe {
            closesocket(self.0);
            WSACleanup();
        }
    }
}

impl Wire for Socket {
    fn write(&mut self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            // SAFETY: the pointer and length come from one live slice.
            let sent = unsafe { send(self.0, bytes.as_ptr(), bytes.len() as i32, 0) };
            ensure!(sent > 0, "Lost the Bluetooth connection");
            bytes = &bytes[sent as usize..];
        }
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        self.limit(SO_RCVTIMEO, timeout)?;
        let mut buffer = [0u8; 1024];
        // SAFETY: the pointer and length come from one live buffer.
        let got = unsafe { recv(self.0, buffer.as_mut_ptr(), buffer.len() as i32, 0) };
        match got {
            n if n > 0 => Ok(Some(buffer[..n as usize].to_vec())),
            // SAFETY: reads this thread's last error.
            n if n < 0 && unsafe { WSAGetLastError() } == WSAETIMEDOUT => Ok(None),
            _ => bail!("Lost the Bluetooth connection"),
        }
    }
}
