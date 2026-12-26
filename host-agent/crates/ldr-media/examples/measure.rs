//! `measure <out dir> <seconds> <saver|standard|smooth|fullhd|fullhd60> <cpu|gpu> <top:render>...`: streams windows and prints what came out.
use ldr_media::*;
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Out {
    file: Vec<u8>,
    frames: u32,
    keys: u32,
    bytes: usize,
    info: String,
    first_ms: u128,
    note: String,
}

fn main() -> anyhow::Result<()> {
    init();
    restore_windows();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let preset = match a[2].as_str() {
        "saver" => Preset::Saver,
        "smooth" => Preset::Smooth,
        "fullhd" => Preset::FullHd,
        "fullhd60" => Preset::FullHdSmooth,
        _ => Preset::Standard,
    };
    let enc = if a[3] == "gpu" {
        EncoderMode::Gpu
    } else {
        EncoderMode::Cpu
    };
    let mut live = Vec::new();
    for w in &a[4..] {
        let (t, r) = w.split_once(':').unwrap();
        let t = Target {
            top_hwnd: t.parse()?,
            render_hwnd: r.parse()?,
        };
        let t0 = Instant::now();
        let jpg = thumbnail(t, 320);
        println!(
            "thumbnail {:?} in {} ms",
            jpg.as_ref().map(Vec::len),
            t0.elapsed().as_millis()
        );
        if let Ok(j) = jpg {
            std::fs::write(format!("{}/{}.jpg", a[0], t.top_hwnd), j)?;
        }
        let o = Arc::new(Mutex::new(Out::default()));
        let (o2, t0) = (o.clone(), Instant::now());
        let s = VideoSession::start(
            t,
            preset,
            enc,
            Box::new(move |e| {
                let mut o = o2.lock().unwrap();
                match e {
                    MediaEvent::Config {
                        width,
                        height,
                        codec,
                        encoder,
                        ..
                    } => {
                        o.info += &format!("{width}x{height} {codec} {encoder:?}; ");
                        o.first_ms = t0.elapsed().as_millis();
                    }
                    MediaEvent::Frame { key, data, .. } => {
                        o.frames += 1;
                        o.keys += key as u32;
                        o.bytes += data.len();
                        o.file.extend_from_slice(&data);
                    }
                    e => o.note += &format!("{e:?} "),
                }
            }),
        )?;
        live.push((t, s, o));
    }
    let secs: u64 = a[1].parse()?;
    std::thread::sleep(Duration::from_secs(secs / 2));
    live.iter().for_each(|l| l.1.request_keyframe());
    std::thread::sleep(Duration::from_secs(secs - secs / 2));
    for (t, s, o) in live {
        drop(s);
        let o = o.lock().unwrap();
        println!(
            "{} fps {:.1} keys {} kbps {} first {} ms | {}{}",
            t.top_hwnd,
            o.frames as f64 / secs as f64,
            o.keys,
            o.bytes * 8 / 1000 / secs as usize,
            o.first_ms,
            o.info,
            o.note
        );
        std::fs::File::create(format!("{}/{}.h264", a[0], t.top_hwnd))?.write_all(&o.file)?;
    }
    println!("gpu {:?}", gpu_memory_mb());
    Ok(())
}
