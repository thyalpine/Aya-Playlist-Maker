use crate::ffmpeg;
use crate::model::Profile;
use crate::server::{self, Clients};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const TS_PACKET: usize = 188;

/// A running stream. Dropping it stops the stream.
pub struct Engine {
    profile: Arc<Mutex<Profile>>,
    restart: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    current: Arc<AtomicUsize>,
    error: Arc<Mutex<Option<String>>>,
    handle: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(profile: Profile, clients: Clients) -> Result<Engine, String> {
        if profile.clips.is_empty() {
            return Err("Add at least one video first.".into());
        }
        for clip in &profile.clips {
            if !clip.path.exists() {
                return Err(format!("Missing video: {}", clip.path.display()));
            }
        }
        if let Some(wm) = &profile.watermark {
            if !wm.path.exists() {
                return Err(format!("Missing watermark image: {}", wm.path.display()));
            }
        }
        let resolution = profile.resolution;

        let mut master = ffmpeg::master_command()
            .spawn()
            .map_err(|e| format!("Could not start ffmpeg (is it installed?): {e}"))?;
        let mut master_in = master.stdin.take().ok_or("ffmpeg input is not available")?;
        let mut master_out = master.stdout.take().ok_or("ffmpeg output is not available")?;

        // Everything the master outputs goes out to the connected players
        thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            loop {
                match master_out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => server::broadcast(&clients, &buf[..n]),
                }
            }
        });

        let shared = Arc::new(Mutex::new(profile));
        let restart = Arc::new(AtomicBool::new(false));
        let quit = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let current = Arc::new(AtomicUsize::new(0));
        let error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let (t_shared, t_restart, t_quit, t_running, t_current, t_error) = (
            shared.clone(),
            restart.clone(),
            quit.clone(),
            running.clone(),
            current.clone(),
            error.clone(),
        );

        let handle = thread::spawn(move || {
            let mut i = 0usize;
            let mut failures = 0usize;
            'outer: loop {
                if t_quit.load(Ordering::Relaxed) {
                    break;
                }
                // Take a fresh copy of the playlist for every clip, so edits apply live.
                // The resolution stays fixed for the whole stream.
                let snapshot = {
                    let mut p = t_shared.lock().unwrap().clone();
                    p.resolution = resolution;
                    p
                };
                if snapshot.clips.is_empty() {
                    thread::sleep(Duration::from_millis(200));
                    continue;
                }
                if i >= snapshot.clips.len() {
                    i = 0;
                }
                t_current.store(i, Ordering::Relaxed);

                let mut child = match ffmpeg::clip_command(&snapshot, &snapshot.clips[i]).spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        *t_error.lock().unwrap() = Some(format!("Could not start ffmpeg: {e}"));
                        break;
                    }
                };
                let mut out = child.stdout.take().unwrap();
                let mut buf = vec![0u8; 65536];
                let mut pending: Vec<u8> = Vec::new();
                let mut sent_any = false;
                let mut restarted = false;

                loop {
                    if t_quit.load(Ordering::Relaxed) {
                        let _ = child.kill();
                        let _ = child.wait();
                        break 'outer;
                    }
                    if t_restart.swap(false, Ordering::Relaxed) {
                        let _ = child.kill();
                        restarted = true;
                        break;
                    }
                    match out.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            // Only send whole 188-byte packets so a cut never leaves half a packet
                            pending.extend_from_slice(&buf[..n]);
                            let usable = pending.len() / TS_PACKET * TS_PACKET;
                            if usable > 0 {
                                if master_in.write_all(&pending[..usable]).is_err() {
                                    let _ = child.kill();
                                    let _ = child.wait();
                                    *t_error.lock().unwrap() =
                                        Some("The stream encoder stopped unexpectedly.".into());
                                    break 'outer;
                                }
                                sent_any = true;
                                pending.drain(..usable);
                            }
                        }
                    }
                }
                let _ = child.wait();

                if restarted {
                    i = 0;
                    failures = 0;
                    continue;
                }
                if sent_any {
                    failures = 0;
                } else {
                    failures += 1;
                    if failures >= snapshot.clips.len() {
                        *t_error.lock().unwrap() =
                            Some("None of the videos could be played. Check the files.".into());
                        break;
                    }
                    thread::sleep(Duration::from_millis(300));
                }
                i += 1;
            }
            drop(master_in);
            let _ = master.kill();
            let _ = master.wait();
            t_running.store(false, Ordering::Relaxed);
        });

        Ok(Engine {
            profile: shared,
            restart,
            quit,
            running,
            current,
            error,
            handle: Some(handle),
        })
    }

    /// Updates the playlist while streaming (applies from the next clip).
    pub fn set_profile(&self, p: Profile) {
        *self.profile.lock().unwrap() = p;
    }

    /// Jump back to the first video.
    pub fn restart(&self) {
        self.restart.store(true, Ordering::Relaxed);
    }

    /// Ask the stream to end.
    pub fn stop(&self) {
        self.quit.store(true, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn current_clip(&self) -> usize {
        self.current.load(Ordering::Relaxed)
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().unwrap().take()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
