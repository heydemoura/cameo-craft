# Cricut Maker protocol notes

What `core/src/cricut` sends, where each part comes from and how sure we are.

**No Maker 3 has confirmed any of this yet.** The app treats a Maker 3 like an
original Maker because both belong to the same family. That is an assumption.

## Sources

- [berthy456/cricut-maker-driver](https://github.com/berthy456/cricut-maker-driver)
  (GPL-3.0-or-later): frames, handshake, replies and a job accepted by one
  original Maker over Bluetooth. Its author reports cutting paper, and lists
  whether a pen reaches the mat as still open.
- [plotter-dev/plotter-studio-cricut](https://github.com/plotter-dev/plotter-studio-cricut)
  (MIT): pressures per material, the clamp bytes and the resting position,
  measured on an Explore Air 2.

Nothing was taken from Cricut's software and no key is included here.

## Link

Classic Bluetooth serial port (RFCOMM), not Low Energy. An original Maker uses
channel 5. The person pairs the machine in the system's settings.

| System | How the link opens |
| --- | --- |
| Linux | Kernel socket. Tries channel 5, then the other low channels |
| Windows | Winsock, which looks the serial port up by service |
| macOS | IOBluetooth in a helper process, which asks the machine for the channel |
| Android | `BluetoothSocket`, which looks the serial port up by service. The app owns it and carries the bytes |

## Frames

- Plain: `[length u16 BE][body]`.
- Encrypted: `[0x8000 | block length, u16 BE][AES-256-ECB block]`. The block is
  `[length u16][body][zeros][checksum]`, padded to 16 bytes. The length is
  big-endian in requests and little-endian in replies. The checksum is the sum
  of every byte before it.
- A command's reply starts with `00` (accepted) or `01` (dropped), then the
  command's number. Queries answer with their own number first.

## Session

`e5` hello, `cf` random seed, `0a` clear errors, `c7` new key. The machine
answers `c7` with 48 bytes that hold a fresh session key, wrapped with a
**machine key**. That key comes from the maker's software, so it isn't in this
repository or the app. The person supplies it and it stays on their computer.

Without it, the app stays in plain frames and reads the status. Whether a
Maker 3 answers a plain status request is the first thing to check.

## Commands this app can send

| Byte | Use | On an original Maker | On a Maker 3 |
| --- | --- | --- | --- |
| `60` | Status: `68 00` no mat, `68 11` ready, `xa 11` working | Seen | Not checked |
| `73` | Buttons: bit `02` of the fourth byte is Go | Seen | Not checked |
| `71` | Forget earlier button presses | Seen | Not checked |
| `30` | Tool state and pressure, pen in clamp A | Accepted | Not checked |
| `30` | The same for a blade in clamp B | Explore Air 2 bytes | Not checked |
| `31` | Motion table, sent whole and not understood | Accepted | Not checked |
| `21` `22` | Begin and end drawing | Accepted | Not checked |
| `43` | Up to 13 points: type, x, y as f32 LE, in inches | Position followed | Not checked |
| `68` | Abort, used by Stop | Not described | Not checked |

Anything else can't be expressed by the `Op` type. That covers firmware,
memory and calibration. `76` (orient blade) is left out on purpose: it silenced
an original Maker until it was restarted.

## Order of live checks

1. No mat: `cargo run --no-default-features --features cricut --example cricut_probe`
   lists paired machines. Add an address to read the status. Nothing moves.
2. Pen on paper, a 10 mm test square. Measure size and position.
3. Stop during a long pen line.
4. Blade on scrap paper.
