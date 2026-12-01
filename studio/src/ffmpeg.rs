//! Finding and running ffmpeg / ffprobe, which decode the video (and any sound format the
//! built-in decoders cannot read).

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Path of an ffmpeg tool (`"ffmpeg"` or `"ffprobe"`): `FOLEYSTUDIO_FFMPEG_DIR` if set, else
/// next to this program, else whatever is on the PATH.
pub fn tool(name: &str) -> PathBuf {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Some(dir) = std::env::var_os("FOLEYSTUDIO_FFMPEG_DIR") {
        let p = PathBuf::from(dir).join(&exe);
        if p.is_file() {
            return p;
        }
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        let p = dir.join(&exe);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from(exe)
}

/// A command for an ffmpeg tool that shows no console window and reads nothing from stdin.
pub fn command(name: &str) -> Command {
    let mut cmd = Command::new(tool(name));
    cmd.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Whether ffmpeg and ffprobe can be run (checked once).
pub fn available() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        ["ffmpeg", "ffprobe"].iter().all(|t| {
            command(t)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    })
}
