//! Drain diagnostics concurrently so a full stderr pipe never blocks raw frame I/O.
use anyhow::{Result, ensure};
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
};

pub struct Process {
    pub child: Child,
    errors: Option<JoinHandle<String>>,
}

impl Process {
    pub fn start(cmd: &mut Command) -> Result<Self> {
        let mut child = cmd.stderr(Stdio::piped()).spawn()?;
        let mut stderr = child.stderr.take().unwrap();
        let errors = thread::spawn(move || {
            let mut tail = Vec::new();
            let mut buf = [0; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > 16384 {
                    tail.drain(..tail.len() - 16384);
                }
            }
            String::from_utf8_lossy(&tail).trim().to_owned()
        });
        Ok(Self {
            child,
            errors: Some(errors),
        })
    }

    pub fn finish(&mut self) -> Result<()> {
        let status = self.child.wait()?;
        let message = self
            .errors
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_default();
        ensure!(status.success(), "FFmpeg {status}: {message}");
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.errors.is_some() {
            let _ = self.child.kill();
            let _ = self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_process_preserves_ffmpeg_diagnostic() -> Result<()> {
        let mut process =
            Process::start(Command::new("ffmpeg").args(["-v", "error", "-edit_invalid_option"]))?;
        let error = process.finish().unwrap_err().to_string();
        assert!(error.contains("edit_invalid_option"), "{error}");
        Ok(())
    }
}
