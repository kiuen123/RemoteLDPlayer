//! The picture of an instance straight from Android, through the server of scrcpy (Apache 2.0, see
//! `assets`). The LDPlayer window keeps its size and place, and may even be covered or minimized.
//!
//! The server is copied into Android for each stream and deletes itself. All connections go through
//! the adb server, so no port is opened.
use std::{
    io::{self, ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use ldr_media::{EncoderKind, EncoderMode, MediaEvent, Preset, codec_string, numbers};

use super::console::adb_service;
use crate::media::{EventSink, Video};

const SERVER: &[u8] = include_bytes!("../../assets/scrcpy-server-v5.2");
/// The server refuses any other, and its protocol may differ between versions.
const VERSION: &str = "5.2";
/// The first picture came after 0.5 to 2.3 seconds on LDPlayer 9, but took over 8 seconds while
/// the instance was loading a game.
const READY: Duration = Duration::from_secs(20);
/// Before another quality is tried again.
const AGAIN: Duration = Duration::from_secs(5);
/// How often a waiting read looks whether it should end.
const LOOK: Duration = Duration::from_millis(100);
/// `TYPE_RESET_VIDEO`: starts the encoder again, which begins with a key frame.
const RESET_VIDEO: [u8; 1] = [17];
const MAX_PACKET: usize = 16 << 20;

#[derive(Debug, PartialEq)]
enum Packet {
    Size(u32, u32),
    /// SPS and PPS.
    Params(Vec<u8>),
    Frame {
        pts_us: u64,
        key: bool,
        data: Vec<u8>,
    },
}

fn packet(from: &mut impl Read) -> io::Result<Packet> {
    let mut head = [0; 12];
    from.read_exact(&mut head)?;
    let word = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    if head[0] & 0x80 != 0 {
        return Ok(Packet::Size(word(4), word(8)));
    }
    let flags = head[0];
    let pts_us = (u64::from(word(0)) << 32 | u64::from(word(4))) & ((1 << 61) - 1);
    let len = word(8) as usize;
    if len > MAX_PACKET {
        return Err(io::Error::other("a packet is too long"));
    }
    let mut data = vec![0; len];
    from.read_exact(&mut data)?;
    Ok(match flags {
        f if f & 0x40 != 0 => Packet::Params(data),
        f => Packet::Frame { pts_us, key: f & 0x20 != 0, data },
    })
}

/// Turns packets into the events that the window capture sends too.
struct Picture {
    fps: u8,
    size: (u32, u32),
    params: Vec<u8>,
    /// Viewers do not know the size or parameters yet.
    new: bool,
    first_pts: Option<u64>,
}

impl Picture {
    fn new(fps: u32) -> Self {
        let fps = fps.try_into().unwrap_or(u8::MAX);
        Self { fps, size: (0, 0), params: Vec::new(), new: true, first_pts: None }
    }

    fn take(&mut self, packet: Packet, events: &EventSink) {
        match packet {
            Packet::Size(w, h) => {
                self.new |= self.size != (w, h);
                self.size = (w, h);
            }
            Packet::Params(params) => {
                self.new |= self.params != params;
                self.params = params;
            }
            Packet::Frame { key: false, .. } if self.new => {}
            Packet::Frame { pts_us, key, data } => {
                if std::mem::take(&mut self.new) {
                    let side = |n: u32| n.try_into().unwrap_or(u16::MAX);
                    events(MediaEvent::Config {
                        width: side(self.size.0),
                        height: side(self.size.1),
                        fps: self.fps,
                        codec: codec_string(&self.params).unwrap_or_else(|| "avc1.42C028".into()),
                        annexb: Bytes::copy_from_slice(&self.params),
                        encoder: EncoderKind::Android,
                    });
                }
                // Every key frame must be decodable by itself.
                let data = if key { [&self.params[..], &data].concat() } else { data };
                let first = *self.first_pts.get_or_insert(pts_us);
                events(MediaEvent::Frame {
                    pts_us: pts_us.saturating_sub(first),
                    key,
                    data: data.into(),
                });
            }
        }
    }
}

/// Reads on until `end` says so. The stream must have a read timeout.
struct Until<'a, F>(&'a TcpStream, F);

impl<F: Fn() -> bool> Read for Until<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if (self.1)() {
                return Err(ErrorKind::ConnectionAborted.into());
            }
            match self.0.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                other => return other,
            }
        }
    }
}

struct Connection {
    video: TcpStream,
    control: TcpStream,
    /// The output of the server. It ends when the server and its clean-up have.
    run: TcpStream,
}

impl Connection {
    fn open(serial: &str, preset: Preset, stop: &AtomicBool) -> Result<Self> {
        let until = Instant::now() + READY;
        let over = || stop.load(Ordering::Relaxed) || Instant::now() > until;
        let name = format!("{:08x}", rand::random::<u32>() >> 1);
        let dir = "/data/local/tmp";
        let file = format!("{dir}/ldr-{name}.jar");

        // First what a stream left behind that was cut off, for example by the end of this program.
        let copy = format!(
            "exec:rm -f {dir}/ldr-* {dir}/oat/*/ldr-*; head -c {} > {file}; wc -c < {file}",
            SERVER.len()
        );
        let mut copy = adb_service(serial, &copy)?;
        copy.write_all(SERVER).context("copy the server")?;
        let mut size = [0; 32];
        let n = copy.read(&mut size).context("copy the server")?;
        let size = String::from_utf8_lossy(&size[..n]);
        ensure!(size.trim() == SERVER.len().to_string(), "the server was not copied: {size}");

        let (long, fps, kbps) = numbers(preset);
        // Android drops every picture that comes sooner than 1 / max_fps after the last one. LDPlayer
        // draws unevenly at about 40, of which a limit of 30 leaves only 20.
        let fps = fps * 3 / 2;
        // Without `power_on` and `clipboard_autosync` it changes nothing inside Android.
        let run = adb_service(
            serial,
            &format!(
                "exec:CLASSPATH={file} app_process / com.genymobile.scrcpy.Server {VERSION} \
                 scid={name} log_level=warn tunnel_forward=true audio=false power_on=false \
                 clipboard_autosync=false send_device_meta=false max_size={long} max_fps={fps} \
                 video_bit_rate={kbps}000 2>&1; rm -f {file}* {dir}/oat/*/ldr-{name}.*"
            ),
        )?;
        run.set_read_timeout(Some(LOOK))?;
        let connect = || -> Result<(TcpStream, TcpStream)> {
            let socket = format!("localabstract:scrcpy_{name}");
            let video = loop {
                // The adb server may accept before the server listens; its first byte is the proof.
                if let Ok(mut video) = adb_service(serial, &socket)
                    && matches!(video.read(&mut [0]), Ok(1))
                {
                    break video;
                }
                ensure!(!over(), "it did not answer");
                std::thread::sleep(Duration::from_millis(30));
            };
            let control = adb_service(serial, &socket)?;
            video.set_read_timeout(Some(LOOK))?;
            let mut codec = [0; 4];
            Until(&video, over).read_exact(&mut codec)?;
            ensure!(codec == *b"h264", "unexpected codec {codec:?}");
            Ok((video, control))
        };
        match connect() {
            Ok((video, control)) => Ok(Self { video, control, run }),
            Err(e) => {
                let mut said = [0; 600];
                let n = (&run).read(&mut said).unwrap_or(0);
                // It may still start and then wait for us for good. The brackets keep the pattern
                // from matching this very command.
                let (first, rest) = name.split_at(1);
                let end = format!("exec:pkill -f 'scid=[{first}]{rest}'; rm -f {file}*");
                if let Ok(mut done) = adb_service(serial, &end) {
                    let _ = done.read(&mut [0]);
                }
                bail!("{e:#}; it said: {}", String::from_utf8_lossy(&said[..n]).trim())
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.video.shutdown(Shutdown::Both);
        let _ = self.control.shutdown(Shutdown::Both);
        // Closing this at once would end the shell before it has removed the files.
        let until = Instant::now() + Duration::from_secs(2);
        let _ = io::copy(&mut Until(&self.run, || Instant::now() > until), &mut io::sink());
    }
}

struct Shared {
    stop: AtomicBool,
    preset: Mutex<Preset>,
    control: Mutex<Option<TcpStream>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A connection that has a picture, with what it sent so far.
struct Opened {
    connection: Connection,
    fps: u32,
    held: Vec<Packet>,
}

type Opener = Arc<dyn Fn(Preset, &AtomicBool) -> Result<Opened> + Send + Sync>;

fn open(serial: &str, preset: Preset, stop: &AtomicBool) -> Result<Opened> {
    let connection = Connection::open(serial, preset, stop)?;
    let until = Instant::now() + READY;
    let over = || stop.load(Ordering::Relaxed) || Instant::now() > until;
    let mut from = Until(&connection.video, over);
    let mut held = Vec::new();
    while !matches!(held.last(), Some(Packet::Frame { key: true, .. })) {
        held.push(packet(&mut from).context("no picture came")?);
    }
    Ok(Opened { connection, fps: numbers(preset).1, held })
}

/// A running stream. Dropping it ends the server.
pub struct Screen {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Screen {
    /// Blocks until the first picture was sent to `events`. After an error nothing is sent.
    pub fn start(serial: String, preset: Preset, events: Arc<EventSink>) -> Result<Self> {
        Self::start_with(Arc::new(move |p, stop| open(&serial, p, stop)), preset, events)
    }

    fn start_with(opener: Opener, preset: Preset, events: Arc<EventSink>) -> Result<Self> {
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            preset: Mutex::new(preset),
            control: Mutex::new(None),
        });
        let first = opener(preset, &shared.stop)?;
        let (connection, picture) = show(first, &shared, &events);
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("ldr-screen".into())
            .spawn(move || run(&s, &opener, preset, connection, picture, &events))?;
        Ok(Self { shared, thread: Some(thread) })
    }
}

/// Sends what a new connection has so far.
fn show(opened: Opened, s: &Shared, events: &EventSink) -> (Connection, Picture) {
    let mut picture = Picture::new(opened.fps);
    for packet in opened.held {
        picture.take(packet, events);
    }
    *lock(&s.control) = opened.connection.control.try_clone().ok();
    (opened.connection, picture)
}

/// Another quality needs another server. The old one stays until the new one has a picture: an
/// instance that is loading a game may take long to start it, or fail.
fn run(
    s: &Arc<Shared>,
    opener: &Opener,
    mut now: Preset,
    mut connection: Connection,
    mut picture: Picture,
    events: &EventSink,
) {
    let mut next: Option<(Preset, JoinHandle<Result<Opened>>)> = None;
    let mut not_before = Instant::now();
    let stopped = || s.stop.load(Ordering::Relaxed);
    loop {
        // Only between packets, so that the old stream can go on.
        let ready = match connection.video.peek(&mut [0]) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(false),
            other => other.map(|_| true),
        };
        let read = ready.and_then(|ready| {
            if ready {
                picture.take(packet(&mut Until(&connection.video, stopped))?, events);
            }
            Ok(())
        });
        if stopped() {
            if let Some((_, opening)) = next {
                let _ = opening.join();
            }
            return;
        }
        let wanted = *lock(&s.preset);
        if next.is_none() && read.is_ok() && wanted != now && Instant::now() >= not_before {
            let (opener, shared) = (opener.clone(), s.clone());
            next = Some((wanted, std::thread::spawn(move || opener(wanted, &shared.stop))));
        }
        // A stream that has ended waits for the one that is on its way.
        if let Some((preset, opening)) = next.take_if(|n| n.1.is_finished() || read.is_err()) {
            match opening.join().unwrap_or_else(|_| Err(anyhow!("it panicked"))) {
                Ok(opened) => {
                    let old;
                    (now, (old, picture)) = (preset, show(opened, s, events));
                    let old = std::mem::replace(&mut connection, old);
                    // Takes a moment, during which nobody would read the new one.
                    std::thread::spawn(move || drop(old));
                    continue;
                }
                Err(e) if !stopped() => {
                    tracing::warn!("another quality from Android has to wait: {e:#}");
                    not_before = Instant::now() + AGAIN;
                }
                Err(_) => {}
            }
        }
        if let Err(e) = read {
            *lock(&s.control) = None;
            if !stopped() {
                events(MediaEvent::Failed(format!("Android's picture ended: {e}")));
            }
            return;
        }
    }
}

impl Video for Screen {
    fn request_keyframe(&self) {
        if let Some(control) = &mut *lock(&self.shared.control) {
            // When this fails the video ends too, and is started again.
            let _ = control.write_all(&RESET_VIDEO);
        }
    }

    /// Android always encodes by itself, so only the preset counts.
    fn set_quality(&self, preset: Preset, _: EncoderMode) {
        *lock(&self.shared.preset) = preset;
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARAMS: &[u8] = &[0, 0, 0, 1, 0x67, 0x42, 0xC0, 0x29, 1, 0, 0, 0, 1, 0x68, 2];

    fn media(flags: u8, pts: u32, data: &[u8]) -> Vec<u8> {
        let pts = pts.to_be_bytes();
        let len = (data.len() as u32).to_be_bytes();
        [&[flags, 0, 0, 0], &pts[..], &len[..], data].concat()
    }

    #[test]
    fn packets_become_a_config_and_frames_that_start_at_zero() {
        let size =
            |w: u32| [&[0x80, 0, 0, 0], &w.to_be_bytes()[..], &720u32.to_be_bytes()].concat();
        let stream = [
            size(1280),
            media(0x40, 0, PARAMS),
            media(0x20, 5000, b"key"),
            media(0, 38_000, b"p"),
            // After a request for a key frame: the same picture, so no new config.
            size(1280),
            media(0x40, 0, PARAMS),
            media(0x20, 71_000, b"key"),
            // Turned: what comes before the next key frame cannot be decoded.
            size(720),
            media(0, 80_000, b"p"),
            media(0x20, 90_000, b"key"),
        ]
        .concat();
        let got = Arc::new(Mutex::new(Vec::new()));
        let sent = got.clone();
        let events: EventSink = Box::new(move |e| {
            lock(&sent).push(match e {
                MediaEvent::Config { width, codec, encoder, annexb, .. } => {
                    assert_eq!((&annexb[..], encoder), (PARAMS, EncoderKind::Android));
                    format!("config {width} {codec}")
                }
                MediaEvent::Frame { pts_us, key, data } => {
                    assert_eq!(key, data.starts_with(PARAMS), "a key frame carries them");
                    format!("{} {pts_us}", if key { "key" } else { "p" })
                }
                other => format!("{other:?}"),
            });
        });
        let (mut from, mut picture) = (&stream[..], Picture::new(30));
        while let Ok(p) = packet(&mut from) {
            picture.take(p, &events);
        }
        let want = [
            "config 1280 avc1.42C029",
            "key 0",
            "p 33000",
            "key 66000",
            "config 720 avc1.42C029",
            "key 85000",
        ];
        assert_eq!(*lock(&got), want);
    }

    /// Both ends of a connection.
    fn pair() -> (TcpStream, TcpStream) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        near.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        (near, listener.accept().unwrap().0)
    }

    #[test]
    fn a_new_quality_replaces_the_old_stream_only_once_it_has_a_picture() {
        let far = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(Mutex::new(vec![Ok(()), Err(()), Ok(())]));
        let (ends, results) = (far.clone(), gate.clone());
        let opener: Opener = Arc::new(move |preset, _| {
            std::thread::sleep(Duration::from_millis(60));
            ensure!(lock(&results).remove(0).is_ok(), "busy");
            let ((video, end), (control, _), (run, _)) = (pair(), pair(), pair());
            lock(&ends).push(end);
            let side = numbers(preset).0;
            let key = Packet::Frame { pts_us: 9, key: true, data: vec![1] };
            let held = vec![Packet::Size(side, 9), Packet::Params(PARAMS.to_vec()), key];
            Ok(Opened { connection: Connection { video, control, run }, fps: 30, held })
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let events: EventSink = Box::new(move |e| match e {
            MediaEvent::Config { width, .. } => lock(&log).push(width),
            MediaEvent::Frame { key: false, .. } => lock(&log).push(0),
            MediaEvent::Frame { .. } => {}
            other => panic!("{other:?}"),
        });
        let wait = |what: &[u16]| {
            let until = Instant::now() + Duration::from_secs(10);
            while *lock(&seen) != what {
                assert!(Instant::now() < until, "{:?} instead of {what:?}", lock(&seen));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let screen = Screen::start_with(opener, Preset::Saver, Arc::new(events)).unwrap();
        wait(&[640]);
        screen.set_quality(Preset::Standard, EncoderMode::Auto);
        while lock(&gate).len() > 1 {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The first try failed. A packet in two parts still arrives whole.
        let p = media(0, 20, b"p");
        lock(&far)[0].write_all(&p[..5]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        lock(&far)[0].write_all(&p[5..]).unwrap();
        wait(&[640, 0]);
        wait(&[640, 0, 1280]);
        lock(&far)[1].write_all(&p).unwrap();
        wait(&[640, 0, 1280, 0]);
        drop(screen);
    }

    #[test]
    fn a_length_that_cannot_be_true_is_refused() {
        let mut head = media(0, 0, b"");
        head[8] = 0xFF;
        assert!(packet(&mut &head[..]).is_err());
    }
}
