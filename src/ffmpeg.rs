use crate::model::{Clip, Profile};
use std::path::Path;
use std::process::{Command, Stdio};

/// True if the file has at least one audio track.
pub fn has_audio(path: &Path) -> bool {
    crate::tools::command("ffprobe")
        .args([
            "-v", "error", "-select_streams", "a:0",
            "-show_entries", "stream=codec_type", "-of", "csv=p=0",
        ])
        .arg(path)
        .output()
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(false)
}

/// Decodes one clip (trim, letterbox, watermark) to MPEG-TS on stdout, in real time.
pub fn clip_command(profile: &Profile, clip: &Clip) -> Command {
    let (w, h) = profile.resolution.size();
    let mut cmd = crate::tools::command("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-re"]);
    if let Some(s) = clip.trim_start {
        cmd.args(["-ss", &s.to_string()]);
    }
    if let Some(e) = clip.trim_end {
        cmd.args(["-to", &e.to_string()]);
    }
    cmd.arg("-i").arg(&clip.path);

    let mut next_input = 1;
    let mut filter = format!(
        "[0:v]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[v]"
    );

    let wm = profile.watermark.as_ref().filter(|_| clip.show_watermark);
    if let Some(wm) = wm {
        cmd.arg("-i").arg(&wm.path);
        next_input += 1;
        let wm_w = ((w as f32 * wm.width) as i32 / 2) * 2;
        let x = (w as f32 * wm.x) as i32;
        let y = (h as f32 * wm.y) as i32;
        filter.push_str(&format!(
            ";[1:v]scale={wm_w}:-1[wm];[v][wm]overlay={x}:{y}[out]"
        ));
    } else {
        filter.push_str(";[v]null[out]");
    }

    // Clips with no audio track get generated silence
    let silent = !has_audio(&clip.path);
    if silent {
        cmd.args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"]);
    }

    cmd.args(["-filter_complex", &filter, "-map", "[out]"]);
    if silent {
        cmd.args(["-map", &format!("{next_input}:a"), "-shortest"]);
    } else {
        cmd.args(["-map", "0:a:0", "-af", "aresample=async=1"]);
    }

    cmd.args([
        "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p",
        "-g", "60", "-keyint_min", "60", "-sc_threshold", "0",
        "-c:a", "aac", "-ar", "48000", "-ac", "2",
        "-f", "mpegts", "pipe:1",
    ]);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped());
    cmd
}

/// The master process: takes the clips one after another on stdin,
/// fixes the timestamps so they keep counting upward, and outputs one continuous stream.
pub fn master_command() -> Command {
    let mut cmd = crate::tools::command("ffmpeg");
    cmd.args([
        "-hide_banner", "-loglevel", "error",
        "-analyzeduration", "2000000", "-probesize", "2000000",
        "-f", "mpegts", "-i", "pipe:0",
        "-c", "copy",
        "-f", "mpegts", "-muxdelay", "0", "-flush_packets", "1",
        "-mpegts_flags", "+resend_headers", "-pat_period", "0.5",
        "pipe:1",
    ]);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    cmd
}
