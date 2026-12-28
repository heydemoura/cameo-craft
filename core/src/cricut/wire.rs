//! Frames, checksums and the encrypted session.
//!
//! Layout and handshake follow berthy456/cricut-maker-driver
//! (GPL-3.0-or-later), observed on an original Cricut Maker.

use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::Aes256;
use anyhow::{ensure, Context, Result};
use std::fmt;

/// The commands this app may send. Firmware, memory and calibration
/// commands are deliberately not representable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    ClearErrors = 0x0a,
    BeginDraw = 0x21,
    EndDraw = 0x22,
    MachineState = 0x30,
    Geometry = 0x31,
    Vectors = 0x43,
    Status = 0x60,
    Abort = 0x68,
    ClearButtons = 0x71,
    Buttons = 0x73,
    NewKey = 0xc7,
    Seed = 0xcf,
    Hello = 0xe5,
}

/// A 32-byte key. It never appears in logs or error messages.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(hidden)")
    }
}

impl Key {
    pub const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// 64 hexadecimal digits. Spaces, colons and line breaks are ignored.
    pub fn parse(text: &str) -> Result<Self> {
        let digits: Vec<u8> = text.chars().filter(|c| !c.is_whitespace() && *c != ':')
            .map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()
            .context("The machine key uses only the digits 0–9 and letters A–F.")?;
        ensure!(digits.len() == 64, "The machine key has 64 characters. This one has {}.", digits.len());
        let mut key = [0; 32];
        for (byte, pair) in key.iter_mut().zip(digits.chunks_exact(2)) {
            *byte = pair[0] << 4 | pair[1];
        }
        Ok(Self(key))
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub(super) fn encrypt(&self, data: &mut [u8]) {
        let cipher = Aes256::new(&Array::from(self.0));
        for block in data.chunks_exact_mut(16) {
            cipher.encrypt_block(block.try_into().expect("16-byte block"));
        }
    }

    pub(super) fn decrypt(&self, data: &mut [u8]) {
        let cipher = Aes256::new(&Array::from(self.0));
        for block in data.chunks_exact_mut(16) {
            cipher.decrypt_block(block.try_into().expect("16-byte block"));
        }
    }

    /// The reply to `NewKey` wraps the session key: offset, key, tail.
    /// Some firmware puts a two-byte length in front.
    pub(super) fn unwrap_session(&self, reply: &[u8]) -> Option<Key> {
        [0, 2].into_iter().find_map(|skip| {
            let mut block = reply.get(skip..skip + 48)?.to_vec();
            self.decrypt(&mut block);
            let at = usize::from(block[0]);
            if at == 0 { return None; }
            block.get(at..at + 32)?.try_into().ok().map(Key)
        })
    }
}

/// `[length][body][zeros][checksum]`, padded to 16 bytes. Requests carry a
/// big-endian length, replies a little-endian one.
pub(super) fn seal(key: &Key, body: &[u8], reply: bool) -> Vec<u8> {
    let mut block = vec![0; (body.len() + 3).next_multiple_of(16)];
    let len = body.len() as u16;
    block[..2].copy_from_slice(&if reply { len.to_le_bytes() } else { len.to_be_bytes() });
    block[2..2 + body.len()].copy_from_slice(body);
    let sum = block.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    *block.last_mut().expect("never empty") = sum;
    key.encrypt(&mut block);
    let mut frame = (0x8000 | block.len() as u16).to_be_bytes().to_vec();
    frame.extend(block);
    frame
}

/// The body inside an encrypted payload, or nothing when the checksum fails.
pub(super) fn open(key: &Key, payload: &[u8], reply: bool) -> Option<Vec<u8>> {
    if payload.is_empty() || payload.len() % 16 != 0 { return None; }
    let mut block = payload.to_vec();
    key.decrypt(&mut block);
    let (sum, rest) = block.split_last()?;
    if rest.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != *sum { return None; }
    let len = [rest[0], rest[1]];
    let len = usize::from(if reply { u16::from_le_bytes(len) } else { u16::from_be_bytes(len) });
    if len == 0 { return None; }
    rest.get(2..2 + len).map(<[u8]>::to_vec)
}

pub(super) fn plain(body: &[u8]) -> Vec<u8> {
    let mut frame = (body.len() as u16).to_be_bytes().to_vec();
    frame.extend(body);
    frame
}

pub(super) struct Frame {
    pub encrypted: bool,
    pub payload: Vec<u8>,
}

/// Take one whole frame off the front of `buffer`.
pub(super) fn take(buffer: &mut Vec<u8>) -> Result<Option<Frame>> {
    let Some(&[a, b]) = buffer.first_chunk::<2>() else { return Ok(None) };
    let head = u16::from_be_bytes([a, b]);
    let len = usize::from(head & 0x7fff);
    ensure!((1..=1024).contains(&len), "The machine sent a reply this app doesn't understand.");
    if buffer.len() < 2 + len { return Ok(None); }
    let payload = buffer[2..2 + len].to_vec();
    buffer.drain(..2 + len);
    Ok(Some(Frame { encrypted: head & 0x8000 != 0, payload }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_padded_summed_and_encrypted() {
        let key = Key([0x2a; 32]);
        let frame = seal(&key, &[0x21, 0, 0, 0], false);
        assert_eq!(frame[..2], [0x80, 16]);
        let mut block = frame[2..].to_vec();
        key.decrypt(&mut block);
        assert_eq!(block, [0, 4, 0x21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x25]);
        assert_eq!(open(&key, &frame[2..], false).unwrap(), [0x21, 0, 0, 0]);
        assert!(open(&Key([1; 32]), &frame[2..], false).is_none(), "a wrong key never yields a body");
    }

    #[test]
    fn thirteen_vectors_fit_a_128_byte_block() {
        let key = Key([3; 32]);
        assert_eq!(seal(&key, &[0; 1 + 13 * 9], false).len(), 2 + 128);
        assert_eq!(seal(&key, &[0; 13], false).len(), 2 + 16);
        assert_eq!(seal(&key, &[0; 14], false).len(), 2 + 32, "the checksum keeps its own byte");
    }

    #[test]
    fn aes_matches_the_published_fips_197_vector() {
        let key: Vec<u8> = (0..32).collect();
        let key = Key(key.try_into().unwrap());
        let mut block: Vec<u8> = (0..16).map(|i| i * 0x11).collect();
        key.encrypt(&mut block);
        assert_eq!(block, [0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49, 0x60, 0x89]);
    }

    #[test]
    fn frames_wait_for_their_last_byte_and_reject_nonsense() {
        let mut buffer = vec![0, 3, 0x60, 0x68];
        assert!(take(&mut buffer).unwrap().is_none());
        buffer.extend([0x11, 0, 1, 0x73]);
        assert_eq!(take(&mut buffer).unwrap().unwrap().payload, [0x60, 0x68, 0x11]);
        assert_eq!(take(&mut buffer).unwrap().unwrap().payload, [0x73]);
        assert!(take(&mut buffer).unwrap().is_none());
        assert!(take(&mut vec![0, 0]).is_err());
        assert!(take(&mut vec![0x7f, 0xff]).is_err());
    }

    #[test]
    fn keys_are_checked_and_never_printed() {
        let text = "00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f\n10:11:12:13:14:15:16:17:18:19:1a:1b:1c:1d:1e:1F";
        let key = Key::parse(text).unwrap();
        assert_eq!(Key::parse(&key.to_hex()).unwrap(), key);
        assert_eq!(format!("{key:?}"), "Key(hidden)");
        for bad in ["", "00", "zz", &"0".repeat(63), &"0".repeat(65)] {
            assert!(Key::parse(bad).is_err());
        }
    }

    #[test]
    fn the_session_key_is_found_with_and_without_a_length_prefix() {
        let wrap = Key([9; 32]);
        let mut block = vec![1u8];
        block.extend([0x44; 32]);
        block.extend([0x55; 15]);
        wrap.encrypt(&mut block);
        assert_eq!(wrap.unwrap_session(&block), Some(Key([0x44; 32])));
        let mut prefixed = vec![0x30, 0];
        prefixed.extend(&block);
        assert_eq!(wrap.unwrap_session(&prefixed), Some(Key([0x44; 32])));
        assert!(wrap.unwrap_session(&block[..47]).is_none());
    }
}
