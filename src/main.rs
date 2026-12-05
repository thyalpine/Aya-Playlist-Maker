mod ffmpeg;
mod model;
mod server;
mod tools;

use model::*;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

const TS_PACKET: usize = 188;

fn usage() {
    eprintln!("APM - Aya Playlist Maker");
    eprintln!();
    eprintln!("Create a profile:");
    eprintln!("  cargo run -- new <profile.apm> <watermark.png or none> <video1> <video2> ...");
    eprintln!();
    eprintln!("Play a profile:");
    eprintln!("  cargo run -- play <profile.apm>");
}

/// Turns a path into a full path, or complains if the file doesn't exist.
fn full_path(p: &str) -> Option<PathBuf> {
    match std::fs::canonicalize(p) {
        Ok(path) => Some(path),
        Err(_) => {
            eprintln!("File not found: {p}");
            None
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("new") if args.len() >= 4 => new_profile(&args[1..]),
        Some("play") if args.len() == 2 => match Profile::load(&args[1]) {
            Ok(profile) => play(profile),
            Err(e) => eprintln!("{e}"),
        },
        _ => usage(),
    }
}

fn new_profile(a: &[String]) {
    let file = &a[0];

    let watermark = if a[1] == "none" {
        None
    } else {
        match full_path(&a[1]) {
            Some(path) => Some(Watermark { path, x: 0.78, y: 0.05, width: 0.18 }),
            None => return,
        }
    };

    let mut clips = Vec::new();
    for v in &a[2..] {
        match full_path(v) {
            Some(path) => clips.push(Clip {
                path,
                trim_start: None,
                trim_end: None,
                show_watermark: true,
            }),
            None => return,
        }
    }

    let profile = Profile { resolution: Resolution::Hd720, watermark, clips };
    match profile.save(file) {
        Ok(()) => println!("Saved {file} with {} clips.", profile.clips.len()),
        Err(e) => eprintln!("{e}"),
    }
}

fn play(profile: Profile) {
    if profile.clips.is_empty() {
        eprintln!("This profile has no clips.");
        return;
    }
    // Check every file up front so a missing one gives a clear message
    for clip in &profile.clips {
        if !clip.path.exists() {
            eprintln!("Missing video: {}", clip.path.display());
            return;
        }
    }
    if let Some(wm) = &profile.watermark {
        if !wm.path.exists() {
            eprintln!("Missing watermark image: {}", wm.path.display());
            return;
        }
    }

    let port: u16 = 8080;
    let clients = server::start(port).expect("could not open the port (is APM already streaming?)");

    std::fs::write(
        "stream.m3u",
        format!("#EXTM3U\n#EXTINF:-1,APM Stream\nhttp://127.0.0.1:{port}/stream.ts\n"),
    )
    .expect("could not write stream.m3u");

    let mut master = ffmpeg::master_command()
        .spawn()
        .expect("could not start ffmpeg (is it installed?)");
    let mut master_in = master.stdin.take().unwrap();
    let mut master_out = master.stdout.take().unwrap();

    let for_players = clients.clone();
    thread::spawn(move || {
        let mut buf = vec![0u8; 65536];
        loop {
            match master_out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => server::broadcast(&for_players, &buf[..n]),
            }
        }
    });

    let restart = Arc::new(AtomicBool::new(false));
    let quit = Arc::new(AtomicBool::new(false));
    {
        let restart = restart.clone();
        let quit = quit.clone();
        thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                match line.unwrap_or_default().trim() {
                    "r" => restart.store(true, Ordering::Relaxed),
                    "q" => {
                        quit.store(true, Ordering::Relaxed);
                        break;
                    }
                    _ => println!("Commands: r = restart playlist, q = quit"),
                }
            }
        });
    }

    println!("Stream is live! Open stream.m3u in VLC.");
    println!("Type  r  then Enter to restart the playlist,  q  then Enter to quit.");

    let mut i = 0;
    'outer: loop {
        if i >= profile.clips.len() {
            i = 0;
        }
        println!("Now playing clip {}", i + 1);

        let mut child = ffmpeg::clip_command(&profile, &profile.clips[i])
            .spawn()
            .expect("could not start ffmpeg for a clip");
        let mut out = child.stdout.take().unwrap();
        let mut buf = vec![0u8; 65536];
        let mut pending: Vec<u8> = Vec::new();
        let mut restarted = false;

        loop {
            if quit.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                break 'outer;
            }
            if restart.swap(false, Ordering::Relaxed) {
                println!("Restarting from clip 1...");
                let _ = child.kill();
                restarted = true;
                break;
            }
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let usable = pending.len() / TS_PACKET * TS_PACKET;
                    if usable > 0 {
                        if master_in.write_all(&pending[..usable]).is_err() {
                            break 'outer;
                        }
                        pending.drain(..usable);
                    }
                }
            }
        }
        let _ = child.wait();
        i = if restarted { 0 } else { i + 1 };
    }

    println!("Stopping stream.");
    drop(master_in);
    let _ = master.kill();
    let _ = master.wait();
    std::process::exit(0);
}
