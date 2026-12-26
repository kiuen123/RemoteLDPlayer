//! LDPlayer's recorded macros, turned into events for Android's touch device.
//!
//! A `.record` file is a list of timed operations. `PutMultiTouch` lists fingers by id with state
//! 1 (down or moved) or 0 (up); an empty list means nothing changed. The longer side of the screen
//! has 19200 units. `ImeClipboard` only mirrors the clipboard of the PC and is not played.
use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

const UNITS: f64 = 19200.0;
/// Size of `struct input_event` on 64-bit Android.
pub const EVENT_SIZE: usize = 24;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const ABS_MT_PRESSURE: u16 = 0x3a;
/// Up to here Windows scancodes and Linux key codes are the same.
const LAST_COMMON_KEY: u16 = 0x58;

#[derive(Deserialize)]
struct Record {
    operations: Vec<Operation>,
    #[serde(rename = "recordInfo")]
    info: Info,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    resolution_width: u32,
    resolution_height: u32,
    #[serde(default)]
    circle_duration: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Operation {
    timing: u64,
    operation_id: String,
    #[serde(default)]
    points: Vec<RecordedPoint>,
    #[serde(default)]
    code: u16,
    #[serde(default)]
    down: bool,
}

#[derive(Deserialize)]
struct RecordedPoint {
    id: i64,
    x: f64,
    y: f64,
    state: u8,
}

/// A finger at a place given as a fraction of the screen.
#[derive(Debug, PartialEq)]
pub struct Point {
    id: i64,
    x: f64,
    y: f64,
    down: bool,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Touch(Vec<Point>),
    Key { code: u16, down: bool },
}

#[derive(Debug, PartialEq)]
pub struct Script {
    pub steps: Vec<(Duration, Step)>,
    /// The whole recording, with the wait after its last step.
    pub length: Duration,
    landscape: bool,
}

impl Script {
    pub fn parse(json: &[u8]) -> Result<Self> {
        let record: Record = serde_json::from_slice(json).context("not a macro")?;
        let (w, h) = (record.info.resolution_width, record.info.resolution_height);
        ensure!(w > 0 && h > 0, "the macro has no resolution");
        let long = f64::from(w.max(h));
        let fraction = |v: f64, side: u32| (v / UNITS * long / f64::from(side)).clamp(0.0, 1.0);
        let step = |op: Operation| {
            let step = match op.operation_id.as_str() {
                "PutMultiTouch" if !op.points.is_empty() => {
                    let point = |p: RecordedPoint| Point {
                        id: p.id,
                        x: fraction(p.x, w),
                        y: fraction(p.y, h),
                        down: p.state != 0,
                    };
                    Step::Touch(op.points.into_iter().map(point).collect())
                }
                "PutScancode" if (1..=LAST_COMMON_KEY).contains(&op.code) => {
                    Step::Key { code: op.code, down: op.down }
                }
                _ => return None,
            };
            Some((Duration::from_millis(op.timing), step))
        };
        let mut steps: Vec<_> = record.operations.into_iter().filter_map(step).collect();
        steps.sort_by_key(|(at, _)| *at);
        ensure!(!steps.is_empty(), "the macro does nothing");
        let last = steps.last().map_or(Duration::ZERO, |(at, _)| *at);
        let length = Duration::from_millis(record.info.circle_duration).max(last);
        Ok(Self { steps, length, landscape: w >= h })
    }

    /// A macro recorded upright cannot be played on a wide screen, nor the other way round.
    pub fn fits(&self, device: &TouchDevice) -> bool {
        self.landscape == device.is_wide()
    }
}

/// Android's multi-touch device, from `getevent -lp`.
#[derive(Clone, Debug, PartialEq)]
pub struct TouchDevice {
    pub path: String,
    pub max_x: i32,
    pub max_y: i32,
    pub max_slot: u16,
    pub has_pressure: bool,
}

impl TouchDevice {
    pub fn find(getevent: &str) -> Option<Self> {
        let max = |block: &str, axis: &str| -> Option<i32> {
            let line = block.lines().find(|l| l.contains(axis))?;
            line.split("max ").nth(1)?.split(',').next()?.trim().parse().ok()
        };
        getevent.split("add device ").skip(1).find_map(|block| {
            let path = block.lines().next()?.split_once(": ")?.1.trim();
            let number = path.strip_prefix("/dev/input/event")?;
            // The path becomes part of a shell command.
            let safe = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
            safe.then_some(())?;
            Some(Self {
                path: path.to_owned(),
                max_x: max(block, "ABS_MT_POSITION_X").filter(|m| *m > 0)?,
                max_y: max(block, "ABS_MT_POSITION_Y").filter(|m| *m > 0)?,
                max_slot: max(block, "ABS_MT_SLOT")?.try_into().ok()?,
                has_pressure: max(block, "ABS_MT_PRESSURE").is_some_and(|m| m > 0),
            })
        })
    }
}

/// How far the touch screen is turned, in quarters, from `dumpsys input`.
pub fn rotation(dump: &str) -> Option<u8> {
    let screen = dump.split_once("DeviceType: touchScreen")?.1;
    let value = screen.split_once("SurfaceOrientation: ")?.1.lines().next()?;
    value.trim().parse().ok().filter(|quarters| *quarters < 4)
}

impl TouchDevice {
    pub fn is_wide(&self) -> bool {
        self.max_x >= self.max_y
    }
}

impl Step {
    /// One finger of a live touch, placed as a fraction of the screen.
    pub fn finger(id: u16, x: f32, y: f32, down: bool) -> Self {
        Self::Touch(vec![Point { id: id.into(), x: x.into(), y: y.into(), down }])
    }

    /// The same for a person who joins in while a macro plays. Recorded ids are never negative.
    pub fn live(id: u16, x: f32, y: f32, down: bool) -> Self {
        Self::Touch(vec![Point { id: -1 - i64::from(id), x: x.into(), y: y.into(), down }])
    }
}

/// Turns steps into input events and remembers what is held down.
pub struct Encoder {
    device: TouchDevice,
    /// Slot by finger id.
    fingers: BTreeMap<i64, u16>,
    keys: Vec<u16>,
    next_tracking_id: u16,
}

impl Encoder {
    pub fn new(device: TouchDevice) -> Self {
        Self { device, fingers: BTreeMap::new(), keys: Vec::new(), next_tracking_id: 0x4000 }
    }

    pub fn encode(&mut self, step: &Step) -> Vec<u8> {
        let mut out = Vec::new();
        match step {
            Step::Touch(points) => {
                for p in points {
                    self.point(&mut out, p);
                }
            }
            Step::Key { code, down: true } if !self.keys.contains(code) => {
                self.keys.push(*code);
                event(&mut out, EV_KEY, *code, 1);
            }
            Step::Key { code, down: false } if self.keys.contains(code) => {
                self.keys.retain(|k| k != code);
                event(&mut out, EV_KEY, *code, 0);
            }
            Step::Key { .. } => {}
        }
        if !out.is_empty() {
            event(&mut out, EV_SYN, 0, 0);
        }
        out
    }

    pub fn is_idle(&self) -> bool {
        self.fingers.is_empty()
    }

    pub fn device(&self) -> &TouchDevice {
        &self.device
    }

    /// Lifts whatever is down in any slot, also what an earlier connection left there.
    pub fn clear(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for slot in (0..=self.device.max_slot).rev() {
            event(&mut out, EV_ABS, ABS_MT_SLOT, slot.into());
            event(&mut out, EV_ABS, ABS_MT_TRACKING_ID, -1);
        }
        event(&mut out, EV_KEY, BTN_TOUCH, 0);
        event(&mut out, EV_SYN, 0, 0);
        out
    }

    fn point(&mut self, out: &mut Vec<u8>, p: &Point) {
        let held = self.fingers.get(&p.id).copied();
        if !p.down {
            if let Some(slot) = held {
                event(out, EV_ABS, ABS_MT_SLOT, slot.into());
                event(out, EV_ABS, ABS_MT_TRACKING_ID, -1);
                self.fingers.remove(&p.id);
                if self.fingers.is_empty() {
                    event(out, EV_KEY, BTN_TOUCH, 0);
                }
            }
            return;
        }
        let free = || (0..=self.device.max_slot).find(|s| !self.fingers.values().any(|u| u == s));
        let Some(slot) = held.or_else(free) else { return };
        event(out, EV_ABS, ABS_MT_SLOT, slot.into());
        if held.is_none() {
            event(out, EV_ABS, ABS_MT_TRACKING_ID, self.next_tracking_id.into());
            if self.device.has_pressure {
                // Without it Android takes the finger for one that hovers, and ignores it. LDPlayer
                // sends the same value.
                event(out, EV_ABS, ABS_MT_PRESSURE, 1);
            }
            self.next_tracking_id = 0x4000 | (self.next_tracking_id + 1);
            if self.fingers.is_empty() {
                event(out, EV_KEY, BTN_TOUCH, 1);
            }
            self.fingers.insert(p.id, slot);
        }
        let place = |v: f64, max: i32| ((v * f64::from(max + 1)) as i32).min(max);
        event(out, EV_ABS, ABS_MT_POSITION_X, place(p.x, self.device.max_x));
        event(out, EV_ABS, ABS_MT_POSITION_Y, place(p.y, self.device.max_y));
    }

    /// Lets go of everything. Also selects slot 0 again: LDPlayer writes to the same device and
    /// leaves out the slot of the first finger, so its next tap would land in the wrong one.
    pub fn release(&mut self) -> Vec<u8> {
        self.lift(|_| true)
    }

    /// Lets go of what the macro holds, and leaves the fingers of a person down.
    pub fn release_macro(&mut self) -> Vec<u8> {
        self.lift(|id| id >= 0)
    }

    fn lift(&mut self, which: impl Fn(i64) -> bool) -> Vec<u8> {
        let ids: Vec<i64> = self.fingers.keys().copied().filter(|id| which(*id)).collect();
        let mut out = Vec::new();
        for id in ids {
            self.point(&mut out, &Point { id, x: 0.0, y: 0.0, down: false });
        }
        for key in self.keys.drain(..) {
            event(&mut out, EV_KEY, key, 0);
        }
        event(&mut out, EV_ABS, ABS_MT_SLOT, 0);
        event(&mut out, EV_SYN, 0, 0);
        out
    }
}

/// The kernel fills in the time.
fn event(out: &mut Vec<u8>, kind: u16, code: u16, value: i32) {
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> TouchDevice {
        TouchDevice {
            path: "/dev/input/event2".into(),
            max_x: 1279,
            max_y: 719,
            max_slot: 15,
            has_pressure: true,
        }
    }

    fn read(bytes: &[u8]) -> Vec<(u16, u16, i32)> {
        assert_eq!(bytes.len() % EVENT_SIZE, 0);
        let short = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
        bytes
            .chunks(EVENT_SIZE)
            .map(|e| {
                let value = i32::from_le_bytes([e[20], e[21], e[22], e[23]]);
                (short(&e[16..]), short(&e[18..]), value)
            })
            .collect()
    }

    const PINCH: &str = r#"{"operations":[
        {"timing":0,"operationId":"ImeClipboard","text":"secret"},
        {"timing":5,"operationId":"PutScancode","code":29,"down":true},
        {"timing":6,"operationId":"PutScancode","code":29,"down":true},
        {"timing":10,"operationId":"PutMultiTouch","points":[{"id":151,"x":9600,"y":5400,"state":1},{"id":152,"x":4800,"y":12255,"state":1}]},
        {"timing":12,"operationId":"PutMultiTouch","points":[]},
        {"timing":20,"operationId":"PutMultiTouch","points":[{"id":151,"x":9615,"y":5400,"state":1}]},
        {"timing":30,"operationId":"PutMultiTouch","points":[{"id":151,"x":9615,"y":5400,"state":0}]}
        ],"recordInfo":{"resolutionWidth":1280,"resolutionHeight":720}}"#;

    #[test]
    fn a_pinch_becomes_two_slots_and_an_empty_step_keeps_the_fingers_down() {
        let script = Script::parse(PINCH.as_bytes()).unwrap();
        let times: Vec<u128> = script.steps.iter().map(|(at, _)| at.as_millis()).collect();
        assert_eq!(times, [5, 6, 10, 20, 30], "clipboard and empty steps are not played");
        let mut e = Encoder::new(device());
        let sent: Vec<_> = script.steps.iter().map(|(_, s)| read(&e.encode(s))).collect();
        assert_eq!(sent[0], [(1, 29, 1), (0, 0, 0)]);
        assert_eq!(sent[1], [], "a repeated key is already down");
        assert_eq!(
            sent[2],
            [
                (3, 0x2f, 0),
                (3, 0x39, 0x4000),
                (3, 0x3a, 1),
                (1, 0x14a, 1),
                (3, 0x35, 640),
                (3, 0x36, 360),
                (3, 0x2f, 1),
                (3, 0x39, 0x4001),
                (3, 0x3a, 1),
                (3, 0x35, 320),
                (3, 0x36, 719), // recorded below the screen
                (0, 0, 0)
            ]
        );
        assert_eq!(sent[3], [(3, 0x2f, 0), (3, 0x35, 641), (3, 0x36, 360), (0, 0, 0)]);
        assert_eq!(sent[4], [(3, 0x2f, 0), (3, 0x39, -1), (0, 0, 0)]);
        assert_eq!(
            read(&e.release()),
            [(3, 0x2f, 1), (3, 0x39, -1), (1, 0x14a, 0), (1, 29, 0), (3, 0x2f, 0), (0, 0, 0)]
        );
        assert_eq!(read(&e.release()), [(3, 0x2f, 0), (0, 0, 0)]);
    }

    #[test]
    fn refuses_files_that_are_not_macros() {
        for bad in [
            "",
            "[]",
            r#"{"operations":[],"recordInfo":{"resolutionWidth":1,"resolutionHeight":1}}"#,
        ] {
            assert!(Script::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_how_the_touch_screen_is_turned_and_not_the_pointer() {
        let dump = "  Device 0: Virtual\n        DeviceType: pointer\n      SurfaceOrientation: 0\n  \
            Device 3: input\n        DeviceType: touchScreen\n      SurfaceWidth: 900px\n      \
            SurfaceOrientation: 1\r\n        OrientationScale: 0.000\n";
        assert_eq!(rotation(dump), Some(1));
        assert_eq!(rotation(&dump.replace("touchScreen", "touchPad")), None);
        assert_eq!(rotation(&dump.replace(": 1", ": 7")), None);
    }

    #[test]
    fn finds_the_touch_device_and_refuses_odd_paths() {
        let list = "add device 1: /dev/input/event4\n  name:     \"mouse\"\n\
            add device 3: /dev/input/event2\n  name:     \"input\"\n  events:\n    \
            ABS (0003): ABS_MT_SLOT           : value 0, min 0, max 15, fuzz 0, flat 0\n                \
            ABS_MT_POSITION_X     : value 0, min 0, max 1279, fuzz 0, flat 0\n                \
            ABS_MT_POSITION_Y     : value 0, min 0, max 719, fuzz 0, flat 0\n                \
            ABS_MT_PRESSURE       : value 0, min 0, max 2, fuzz 0, flat 0\n";
        assert_eq!(TouchDevice::find(list), Some(device()));
        assert_eq!(TouchDevice::find(&list.replace("event2", "event2;reboot")), None);
        assert!(!Script::parse(PINCH.as_bytes()).unwrap().fits(&TouchDevice {
            max_x: 719,
            max_y: 1279,
            ..device()
        }));
    }
}
