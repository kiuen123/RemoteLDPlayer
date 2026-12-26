//! `soak <top:render> <cycles> <hold ms>`: opens and closes the stream over and over, with input and
//! thumbnails, and stops as soon as the window is gone. Run it only on an instance that may crash.
use ldr_media::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsWindow};

fn main() -> anyhow::Result<()> {
    init();
    restore_windows();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (t, r) = a[0].split_once(':').unwrap();
    let t = Target {
        top_hwnd: t.parse()?,
        render_hwnd: r.parse()?,
    };
    let (cycles, hold): (u32, u64) = (a[1].parse()?, a[2].parse()?);
    let begin = Instant::now();
    let mut empty = 0;
    let skip: u32 = a.get(3).map_or(0, |s| s.parse().unwrap());
    for n in 1 + skip..=cycles + skip {
        eprint!("{n} ");
        let preset = [Preset::Standard, Preset::Smooth, Preset::Saver][n as usize % 3];
        let enc = [EncoderMode::Cpu, EncoderMode::Gpu][n as usize / 3 % 2];
        let frames = Arc::new(AtomicU32::new(0));
        let f = frames.clone();
        let s = VideoSession::start(
            t,
            preset,
            enc,
            Box::new(move |e| match e {
                MediaEvent::Frame { .. } => {
                    f.fetch_add(1, Ordering::Relaxed);
                }
                MediaEvent::Closed | MediaEvent::Failed(_) => println!("event {e:?}"),
                _ => {}
            }),
        )?;
        let mut input = InputTarget::new(t)?;
        std::thread::sleep(Duration::from_millis(hold / 2));
        input.key(true, 0x2A)?; // Shift, which types nothing
        input.key(false, 0x2A)?;
        let _ = thumbnail(t, 320);
        std::thread::sleep(Duration::from_millis(hold / 2));
        drop(input);
        drop(s);
        empty += u32::from(frames.load(Ordering::Relaxed) == 0);
        if !unsafe { IsWindow(Some(HWND(t.top_hwnd as *mut _))) }.as_bool() {
            println!(
                "WINDOW GONE in cycle {n} after {:?} ({preset:?} {enc:?})",
                begin.elapsed()
            );
            std::process::exit(2);
        }
    }
    println!(
        "ok: {cycles} cycles in {:?}, {empty} without a picture, gpu {:?}",
        begin.elapsed(),
        gpu_memory_mb()
    );
    Ok(())
}
