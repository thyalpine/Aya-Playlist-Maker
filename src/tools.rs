use std::path::PathBuf;
use std::process::Command;

/// Starts a helper program (ffmpeg, ffprobe or ffplay).
/// It looks next to APM first (so a bundled copy gets used), then on the system.
pub fn command(name: &str) -> Command {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let mut cmd = match bundled(&file) {
        Some(path) => Command::new(path),
        None => Command::new(name),
    };
    hide_console(&mut cmd);
    cmd
}

fn bundled(file: &str) -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let candidates = [
        dir.join(file),
        dir.join("ffmpeg").join(file),
        dir.join("..").join("lib").join("apm").join(file),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// On Windows, stop a black console window from flashing up for every helper program.
#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    cmd.stderr(std::process::Stdio::null());
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}
