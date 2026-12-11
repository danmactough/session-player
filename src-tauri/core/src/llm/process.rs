//! Running a model CLI once: the prompt on stdin, cancellation and a timeout
//! that kill its whole process group, and its output kept for the log.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};

use super::Cancelled;
use crate::runlog;

/// Stops a call that hangs (a network stall, say) rather than leave it running.
const TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub fn check_version(bin: &std::path::Path, env: &[(String, String)]) -> anyhow::Result<()> {
    let mut child = Command::new(bin).arg("--version").envs(env.iter().cloned()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        .with_context(|| format!("Couldn't run {}", bin.display()))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() { return Ok(()); }
            bail!("{} could not start ({status})", bin.display());
        }
        if started.elapsed() >= Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{} did not answer --version", bin.display());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    /// The first line of stderr that has text, for the error the app shows.
    pub fn first_error_line(&self) -> &str {
        self.stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("no output")
    }

    /// The end of stderr and stdout, appended to an error after its first line so the log
    /// keeps them while the app shows only that line.
    pub fn detail(&self) -> String {
        let mut out = String::new();
        if !self.stderr.trim().is_empty() {
            out.push_str(&format!("\nstderr:\n{}", runlog::tail(&self.stderr, runlog::MAX_OUTPUT)));
        }
        let stdout = String::from_utf8_lossy(&self.stdout);
        if !stdout.trim().is_empty() {
            out.push_str(&format!("\nstdout:\n{}", runlog::tail(&stdout, runlog::MAX_OUTPUT)));
        }
        out
    }
}

/// Runs `cmd` in its own process group with `input` on stdin. `name` is used in errors.
pub fn run(name: &str, mut cmd: Command, input: &str, cancel: &Arc<AtomicBool>) -> anyhow::Result<Output> {
    use std::os::unix::process::CommandExt;
    let mut child = cmd
        // A group of its own, so cancelling stops anything it started too.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Couldn't run {}", cmd.get_program().to_string_lossy()))?;

    // Each pipe gets its own thread so a full one can't stall the others.
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_string();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let mut stderr = child.stderr.take().expect("piped");
    let err_reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stderr.read_to_string(&mut out);
        out
    });

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancel.load(Ordering::SeqCst) || started.elapsed() > TIMEOUT {
            // The shell's own kill, in the one spelling dash and bash both read as a negative
            // group id. procps-ng 4.0.2's /bin/kill reads `-KILL -<pgid>` as a signal to process
            // group 9, which killed whatever unrelated process led that group.
            let _ = Command::new("/bin/sh").args(["-c", "kill -s KILL -- \"-$1\"", "sh", &child.id().to_string()]).status();
            let _ = child.kill();
            let _ = child.wait();
            if cancel.load(Ordering::SeqCst) {
                return Err(Cancelled.into());
            }
            bail!("{name} didn't answer within {} minutes", TIMEOUT.as_secs() / 60);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = writer.join();
    let stdout = reader.join().map_err(|_| anyhow!("Couldn't read {name}'s output"))??;
    let stderr = err_reader.join().unwrap_or_default();
    Ok(Output { status, stdout, stderr })
}

/// A new empty folder to run in, so the CLI finds no project instructions or settings.
/// Removed when dropped.
pub struct EmptyDir(pub PathBuf);

impl EmptyDir {
    pub fn new(name: &str) -> anyhow::Result<EmptyDir> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("sp-{name}-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(EmptyDir(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
