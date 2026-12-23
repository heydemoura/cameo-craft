//! Deterministic GRBL response fixture. This simulates controller replies,
//! not timing, acceleration, optical output or USB throughput.
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::time::Duration;

#[derive(Default)]
pub struct Simulator {
    replies: VecDeque<u8>,
    position: (f64, f64),
    hold: bool,
    count: usize,
}

impl Write for Simulator {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let response = match bytes {
            b"$I\n" => {
                "[VER:1.1f.sim:]\n[software versions: CV40-MASTER-Release Vsim]\nID:sim-device\nok\n"
            }
            b"$$\n" => {
                "$13=0\n$30=1000\n$31=0\n$32=1\n$110=12000\n$111=12000\n$120=500\n$121=500\n$130=381\n$131=305\n$160=1\n$165=1\nok\n"
            }
            b"$#\n" => "[G54:0,0,0]\n[G92:0,0,0]\n[TLO:0]\nok\n",
            b"$G\n" => "[GC:G0 G54 G17 G21 G90 G94 M5 M9 T0 F0 S0]\nok\n",
            b"?" => {
                let state = if self.hold { "Hold:0" } else { "Idle" };
                let (x, y) = self.position;
                self.replies.extend(
                    format!("<{state}|MPos:{x:.3},{y:.3},0|FS:0,0|Ov:100,100,100>\r\n").bytes(),
                );
                ""
            }
            b"!" => {
                self.hold = true;
                ""
            }
            b"~" => {
                self.hold = false;
                ""
            }
            b"\x18" => {
                self.hold = false;
                "Grbl 1.1f\n"
            }
            _ => {
                if let Ok(text) = std::str::from_utf8(bytes)
                    && let Some(target) = crate::program::target(text.trim())
                {
                    self.position = target;
                }
                // Leave time to operate Pause on small test jobs.
                if self.count < 15 {
                    std::thread::sleep(Duration::from_millis(55));
                }
                self.count += 1;
                if bytes == b"M2\n" {
                    self.count = 0;
                }
                "ok\r\n"
            }
        };
        self.replies.extend(response.bytes());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Simulator {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.replies.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
            return Err(io::ErrorKind::TimedOut.into());
        }
        // Split replies to exercise the same line decoder as real devices.
        let n = buf.len().min(23);
        self.replies.read(&mut buf[..n])
    }
}
