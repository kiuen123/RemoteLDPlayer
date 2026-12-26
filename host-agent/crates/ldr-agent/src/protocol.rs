//! Binary WebSocket messages, see `protocol/binary-stream-spec.md`.
use bytes::{BufMut, Bytes, BytesMut};
use ldr_media::{EncoderKind, EncoderMode, Preset, TouchAct};

use crate::error::Code;

pub const PROTO: u16 = 1;
/// Larger than any valid uplink message (Text: 3 + 1024).
pub const MAX_UPLINK: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Back,
    Home,
    Recent,
    VolumeUp,
    VolumeDown,
    Shake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    View,
    Control,
    /// A small picture in a list. It only watches, always in the smallest quality unless somebody
    /// views the instance, and does not count as a viewer.
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hello {
    pub mode: Mode,
    pub preset: Preset,
    pub encoder: EncoderMode,
    pub view_w: u16,
    pub view_h: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Up {
    Touch {
        act: TouchAct,
        pointer: u16,
        x: f32,
        y: f32,
        pressure: u16,
    },
    Scroll {
        x: f32,
        y: f32,
        dx: i16,
        dy: i16,
    },
    Key {
        down: bool,
        scancode: u16,
    },
    Text(String),
    Quality {
        preset: Preset,
        encoder: EncoderMode,
    },
    Hello(Hello),
    /// A Hello of another protocol version; the rest of its layout is unknown.
    HelloOther(u16),
    KeyframeRequest,
    Ping(u64),
    LeaseRequest,
    LeaseRelease,
    Action {
        req_id: u16,
        action: Action,
    },
    MacroRun {
        req_id: u16,
        name: String,
    },
    MacroStop {
        req_id: u16,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Malformed;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Malformed)?;
        self.0 = tail;
        Ok(head)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Malformed> {
        self.take(N)?.try_into().map_err(|_| Malformed)
    }
    fn u8(&mut self) -> Result<u8, Malformed> {
        Ok(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, Malformed> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    fn i16(&mut self) -> Result<i16, Malformed> {
        Ok(i16::from_be_bytes(self.array()?))
    }
    /// A position across the picture: finite, clamped to 0..1.
    fn unit(&mut self) -> Result<f32, Malformed> {
        let v = f32::from_be_bytes(self.array()?);
        if v.is_finite() { Ok(v.clamp(0.0, 1.0)) } else { Err(Malformed) }
    }
    fn bool(&mut self) -> Result<bool, Malformed> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Malformed),
        }
    }
    fn string(&mut self) -> Result<String, Malformed> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        Ok(std::str::from_utf8(bytes).map_err(|_| Malformed)?.to_owned())
    }
    fn preset(&mut self) -> Result<Preset, Malformed> {
        match self.u8()? {
            0 => Ok(Preset::Saver),
            1 => Ok(Preset::Standard),
            2 => Ok(Preset::Smooth),
            3 => Ok(Preset::FullHd),
            4 => Ok(Preset::FullHdSmooth),
            _ => Err(Malformed),
        }
    }
    fn encoder(&mut self) -> Result<EncoderMode, Malformed> {
        match self.u8()? {
            0 => Ok(EncoderMode::Auto),
            1 => Ok(EncoderMode::Cpu),
            2 => Ok(EncoderMode::Gpu),
            _ => Err(Malformed),
        }
    }
}

pub fn decode(message: &[u8]) -> Result<Up, Malformed> {
    let mut r = Reader(message);
    let up = match r.u8()? {
        0x10 => Up::Touch {
            act: match r.u8()? {
                0 => TouchAct::Down,
                1 => TouchAct::Move,
                2 => TouchAct::Up,
                3 => TouchAct::Cancel,
                _ => return Err(Malformed),
            },
            pointer: r.u16()?,
            x: r.unit()?,
            y: r.unit()?,
            pressure: r.u16()?,
        },
        0x11 => {
            r.u8()?; // reserved
            Up::Scroll { x: r.unit()?, y: r.unit()?, dx: r.i16()?, dy: r.i16()? }
        }
        0x12 => Up::Key { down: !r.bool()?, scancode: r.u16()? },
        0x13 => {
            let text = r.string()?;
            if text.is_empty() || text.len() > 1024 {
                return Err(Malformed);
            }
            Up::Text(text)
        }
        0x14 => Up::Quality { preset: r.preset()?, encoder: r.encoder()? },
        0x15 => {
            let proto = r.u16()?;
            if proto != PROTO {
                return Ok(Up::HelloOther(proto));
            }
            Up::Hello(Hello {
                mode: match r.u8()? {
                    0 => Mode::View,
                    1 => Mode::Control,
                    2 => Mode::Preview,
                    _ => return Err(Malformed),
                },
                preset: r.preset()?,
                encoder: r.encoder()?,
                view_w: r.u16()?,
                view_h: r.u16()?,
            })
        }
        0x16 => Up::KeyframeRequest,
        0x17 => Up::Ping(u64::from_be_bytes(r.array()?)),
        0x18 => {
            if r.bool()? {
                Up::LeaseRelease
            } else {
                Up::LeaseRequest
            }
        }
        0x19 => Up::Action {
            req_id: r.u16()?,
            action: match r.u16()? {
                1 => Action::Back,
                2 => Action::Home,
                3 => Action::Recent,
                4 => Action::VolumeUp,
                5 => Action::VolumeDown,
                6 => Action::Shake,
                _ => return Err(Malformed),
            },
        },
        0x1A => {
            let run = r.bool()?;
            let req_id = r.u16()?;
            let name = r.string()?;
            if name.len() > 255 {
                return Err(Malformed);
            }
            if run { Up::MacroRun { req_id, name } } else { Up::MacroStop { req_id } }
        }
        _ => return Err(Malformed),
    };
    if r.0.is_empty() { Ok(up) } else { Err(Malformed) }
}

pub fn preset_id(p: Preset) -> u8 {
    match p {
        Preset::Saver => 0,
        Preset::Standard => 1,
        Preset::Smooth => 2,
        Preset::FullHd => 3,
        Preset::FullHdSmooth => 4,
    }
}

pub fn encoder_id(e: EncoderMode) -> u8 {
    match e {
        EncoderMode::Auto => 0,
        EncoderMode::Cpu => 1,
        EncoderMode::Gpu => 2,
    }
}

fn kind_id(e: EncoderKind) -> u8 {
    match e {
        EncoderKind::Cpu => 1,
        EncoderKind::Gpu => 2,
        EncoderKind::Android => 3,
    }
}

fn message(kind: u8, pts_us: u64, payload: &[&[u8]]) -> Bytes {
    let len: usize = payload.iter().map(|p| p.len()).sum();
    let mut b = BytesMut::with_capacity(13 + len);
    b.put_u8(kind);
    b.put_u64(pts_us);
    b.put_u32(len as u32);
    for part in payload {
        b.put_slice(part);
    }
    b.freeze()
}

pub fn config(width: u16, height: u16, fps: u8, codec: &str, annexb: &[u8]) -> Bytes {
    let [w, h] = [width, height].map(u16::to_be_bytes);
    message(0x01, 0, &[&w, &h, &[fps, codec.len() as u8], codec.as_bytes(), annexb])
}

pub fn frame(key: bool, pts_us: u64, annexb: &[u8]) -> Bytes {
    message(if key { 0x02 } else { 0x03 }, pts_us, &[annexb])
}

pub struct Stats {
    pub fps_x10: u16,
    pub bitrate_kbps: u32,
    pub dropped: u32,
    pub encoder: EncoderKind,
    pub viewers: u8,
}

pub fn stats(s: &Stats) -> Bytes {
    message(
        0x05,
        0,
        &[
            &s.fps_x10.to_be_bytes(),
            &s.bitrate_kbps.to_be_bytes(),
            &s.dropped.to_be_bytes(),
            &[kind_id(s.encoder), s.viewers],
        ],
    )
}

pub struct ServerHello {
    pub result: Code,
    pub lease: bool,
    pub preset: Preset,
    pub encoder: EncoderMode,
    pub width: u16,
    pub height: u16,
}

pub fn server_hello(h: &ServerHello) -> Bytes {
    message(
        0x06,
        0,
        &[
            &PROTO.to_be_bytes(),
            &(h.result as u16).to_be_bytes(),
            &[u8::from(h.lease), preset_id(h.preset), encoder_id(h.encoder)],
            &h.width.to_be_bytes(),
            &h.height.to_be_bytes(),
        ],
    )
}

pub fn status(code: Code, arg: u32) -> Bytes {
    message(0x07, 0, &[&(code as u16).to_be_bytes(), &arg.to_be_bytes()])
}

pub fn pong(client_time: u64) -> Bytes {
    message(0x08, 0, &[&client_time.to_be_bytes()])
}

pub fn action_result(req_id: u16, result: Code) -> Bytes {
    message(0x0A, 0, &[&req_id.to_be_bytes(), &(result as u16).to_be_bytes()])
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../../protocol/test-vectors/vectors.json"))
            .unwrap()
    }

    fn fields_of(up: Up) -> Value {
        match up {
            Up::Touch { act, pointer, x, y, pressure } => {
                json!({"type":"touch","act":act as u8,"pointer_id":pointer,"x":x,"y":y,"pressure":pressure})
            }
            Up::Scroll { x, y, dx, dy } => json!({"type":"scroll","x":x,"y":y,"dx":dx,"dy":dy}),
            Up::Key { down, scancode } => {
                json!({"type":"key","act":u8::from(!down),"scancode":scancode})
            }
            Up::Text(text) => json!({"type":"text","text":text}),
            Up::Quality { preset, encoder } => {
                json!({"type":"quality","preset":preset_id(preset),"encoder":encoder_id(encoder)})
            }
            Up::Hello(h) => json!({"type":"hello","proto":1,"mode":h.mode as u8,
                "preset":preset_id(h.preset),"encoder":encoder_id(h.encoder),
                "view_w":h.view_w,"view_h":h.view_h}),
            Up::HelloOther(proto) => json!({"type":"hello","proto":proto}),
            Up::KeyframeRequest => json!({"type":"keyframe_request"}),
            Up::Ping(t) => json!({"type":"ping","client_time":t}),
            Up::LeaseRequest => json!({"type":"lease","act":0}),
            Up::LeaseRelease => json!({"type":"lease","act":1}),
            Up::Action { req_id, action } => {
                json!({"type":"action","req_id":req_id,"action":action as u16 + 1})
            }
            Up::MacroRun { req_id, name } => {
                json!({"type":"macro","act":1,"req_id":req_id,"name":name})
            }
            Up::MacroStop { req_id } => json!({"type":"macro","act":0,"req_id":req_id}),
        }
    }

    fn encode_fields(f: &Value) -> Bytes {
        let n = |k: &str| f[k].as_u64().unwrap();
        let annexb = || hex(f["annexb_hex"].as_str().unwrap());
        match f["type"].as_str().unwrap() {
            "config" => config(
                n("width") as u16,
                n("height") as u16,
                n("fps") as u8,
                f["codec"].as_str().unwrap(),
                &annexb(),
            ),
            "idr" => frame(true, n("pts_us"), &annexb()),
            "p_frame" => frame(false, n("pts_us"), &annexb()),
            "stats" => stats(&Stats {
                fps_x10: n("fps_x10") as u16,
                bitrate_kbps: n("bitrate_kbps") as u32,
                dropped: n("dropped") as u32,
                encoder: if n("encoder") == 1 { EncoderKind::Cpu } else { EncoderKind::Gpu },
                viewers: n("viewers") as u8,
            }),
            "server_hello" => {
                assert_eq!((n("proto"), n("result"), n("preset"), n("encoder")), (1, 0, 1, 1));
                server_hello(&ServerHello {
                    result: Code::Ok,
                    lease: n("lease") == 1,
                    preset: Preset::Standard,
                    encoder: EncoderMode::Cpu,
                    width: n("width") as u16,
                    height: n("height") as u16,
                })
            }
            "status" => {
                assert_eq!(n("code"), 16);
                status(Code::LeaseLost, n("arg") as u32)
            }
            "pong" => pong(n("client_time")),
            "action_result" => {
                assert_eq!(n("result"), 0);
                action_result(n("req_id") as u16, Code::Ok)
            }
            other => panic!("vector type {other} is not covered"),
        }
    }

    #[test]
    fn every_valid_vector() {
        for v in vectors()["valid"].as_array().unwrap() {
            let bytes = hex(v["hex"].as_str().unwrap());
            if v["dir"] == "up" {
                assert_eq!(fields_of(decode(&bytes).unwrap()), v["fields"], "{}", v["name"]);
            } else {
                assert_eq!(encode_fields(&v["fields"]), bytes, "{}", v["name"]);
            }
        }
    }

    #[test]
    fn every_invalid_vector_is_malformed() {
        for v in vectors()["invalid_uplink"].as_array().unwrap() {
            assert_eq!(decode(&hex(v["hex"].as_str().unwrap())), Err(Malformed), "{}", v["name"]);
        }
    }

    #[test]
    fn truncated_or_extended_messages_never_decode() {
        for v in vectors()["valid"].as_array().unwrap().iter().filter(|v| v["dir"] == "up") {
            let mut bytes = hex(v["hex"].as_str().unwrap());
            for cut in 0..bytes.len() {
                assert_eq!(decode(&bytes[..cut]), Err(Malformed), "{} cut at {cut}", v["name"]);
            }
            bytes.push(0);
            assert_eq!(decode(&bytes), Err(Malformed), "{} with a spare byte", v["name"]);
        }
    }

    #[test]
    fn unknown_enum_values_are_malformed() {
        for h in [
            "12020011",
            "140500",
            "140003",
            "150001030100050002d0",
            "1802",
            "1900070000",
            "1900070007",
            "1a0200080000",
            "130000",
        ] {
            assert_eq!(decode(&hex(h)), Err(Malformed), "{h}");
        }
    }

    #[test]
    fn positions_outside_the_picture_are_clamped() {
        let mut m = hex("100000013e8000003f000000ffff");
        m[4..8].copy_from_slice(&(-3.0f32).to_be_bytes());
        m[8..12].copy_from_slice(&7.0f32.to_be_bytes());
        assert!(matches!(decode(&m), Ok(Up::Touch { x: 0.0, y: 1.0, .. })));
    }

    #[test]
    fn a_newer_hello_is_reported_not_malformed() {
        assert_eq!(decode(&hex("150002aabbccddeeff00112233")), Ok(Up::HelloOther(2)));
    }
}
