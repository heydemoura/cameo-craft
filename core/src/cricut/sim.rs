//! A pretend Maker for the tests and for trying the app without a machine.
//! It answers with the reply shapes published for an original Maker.

use super::{wire, Device, Key, Pace, Wire};
use anyhow::Result;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ID: &str = "pretend-maker";
/// Made up for the pretend machine. No real one accepts it.
pub const KEY: Key = Key::new(*b"pretend maker key, not a real 1!");
const SESSION: Key = Key::new([0x44; 32]);

pub(super) const PACE: Pace = Pace {
    reply: Duration::from_millis(500),
    poll: Duration::from_millis(20),
    go: Duration::from_secs(30),
    idle: Duration::from_secs(30),
};

pub fn device() -> Device {
    Device { id: ID.into(), name: "Pretend Cricut Maker 3".into() }
}

/// What the machine saw and how it should behave.
#[derive(Debug)]
pub(super) struct State {
    pub commands: Vec<Vec<u8>>,
    pub mat: bool,
    /// How many button polls pass before Go is pressed.
    pub go_after: usize,
    /// How many path frames to refuse, as a full queue does.
    pub full: usize,
    pub refuse: Option<u8>,
    pub busy: Duration,
    pub mute: bool,
    pub bad_keys: usize,
}

impl Default for State {
    fn default() -> Self {
        Self { commands: vec![], mat: true, go_after: 60, full: 0, refuse: None,
            busy: Duration::from_secs(4), mute: false, bad_keys: 0 }
    }
}

#[derive(Default)]
pub(super) struct Machine {
    pub state: Arc<Mutex<State>>,
    input: Vec<u8>,
    output: VecDeque<Vec<u8>>,
    encrypted: bool,
    polls: usize,
    until: Option<Instant>,
}

impl Machine {
    fn handle(&mut self, frame: wire::Frame) {
        let mut state = self.state.lock().unwrap();
        // After the key exchange a Maker ignores plain frames.
        if frame.encrypted != self.encrypted { return; }
        let body = if self.encrypted {
            let Some(body) = wire::open(&SESSION, &frame.payload, false) else { return };
            body
        } else {
            frame.payload
        };
        state.commands.push(body.clone());
        if state.mute { return; }
        let op = body[0];
        let verdict = |ok: bool| vec![u8::from(!ok), op, 0x84, 0x01, 0xc7];
        let refused = state.refuse == Some(op);
        let reply = match op {
            0xc7 => {
                let mut block = vec![1u8];
                block.extend([0x44; 32]);
                block.extend([0x55; 15]);
                if state.bad_keys > 0 {
                    state.bad_keys -= 1;
                    block[0] = 0;
                } else {
                    self.encrypted = true;
                }
                KEY.encrypt(&mut block);
                let mut frame = 0x8030u16.to_be_bytes().to_vec();
                frame.extend(block);
                self.output.push_back(frame);
                return;
            }
            0x60 => {
                let busy = self.until.is_some_and(|t| Instant::now() < t);
                vec![0x60, if busy { 0x0a } else { 0x68 }, if state.mat { 0x11 } else { 0 }, 0, 0, 0, 0, 0, 0]
            }
            0x71 => { self.polls = 0; body }
            0x73 => {
                self.polls += 1;
                let button = if self.polls > state.go_after { 0x02 } else { 0 };
                vec![0x73, if state.mat { 0xd3 } else { 0xc3 }, 0x0f, button, 0x03, 0]
            }
            0x43 => {
                // Position reports come unasked between the replies.
                self.output.push_back(wire::seal(&SESSION, &[0xb9, 0, 0, 0, 0, 0, 0, 0, 0], true));
                let full = state.full > 0;
                if full { state.full -= 1 } else { self.until = Some(Instant::now() + state.busy); }
                verdict(!full && !refused)
            }
            0x68 => { self.until = None; return; }
            0x21 | 0x22 | 0x30 | 0x31 => verdict(!refused),
            _ => return,
        };
        let reply = if self.encrypted { wire::seal(&SESSION, &reply, true) } else { wire::plain(&reply) };
        self.output.push_back(reply);
    }
}

impl Wire for Machine {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.input.extend(bytes);
        while let Some(frame) = wire::take(&mut self.input)? { self.handle(frame); }
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if self.output.is_empty() { std::thread::sleep(timeout); }
        Ok(self.output.pop_front())
    }
}
