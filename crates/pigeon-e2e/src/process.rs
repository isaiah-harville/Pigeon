// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::io::{BufRead, BufReader, Read};
use std::net::TcpListener;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::DEADLINE;

/// A child process whose output is kept for failure messages. It is killed
/// and reaped when dropped, so a failing scenario leaves nothing running.
pub struct Process {
    name: &'static str,
    child: Child,
    lines: Receiver<String>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Process {
    pub fn spawn(name: &'static str, mut command: Command) -> Self {
        command.stdin(Stdio::null());
        Self::start(name, command)
    }

    pub fn spawn_with_input(name: &'static str, mut command: Command) -> (Self, ChildStdin) {
        command.stdin(Stdio::piped());
        let mut process = Self::start(name, command);
        let input = process.child.stdin.take().expect("a piped input");
        (process, input)
    }

    fn start(name: &'static str, mut command: Command) -> Self {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {name} ({command:?}): {error}"));
        let (tx, lines) = mpsc::channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        forward(child.stdout.take().unwrap(), tx.clone(), log.clone());
        forward(child.stderr.take().unwrap(), tx, log.clone());
        Self {
            name,
            child,
            lines,
            log,
        }
    }

    /// Waits until the process prints a line containing `text`.
    pub fn wait_for_line(&mut self, text: &str) -> String {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(remaining) {
                Ok(line) if line.contains(text) => return line,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "{} did not print \"{text}\" within {DEADLINE:?}; output:\n{}",
                        self.name,
                        self.output()
                    )
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let status = self.child.wait().ok();
                    panic!(
                        "{} exited ({status:?}) before printing \"{text}\"; output:\n{}",
                        self.name,
                        self.output()
                    )
                }
            }
        }
    }

    pub fn output(&self) -> String {
        self.log.lock().unwrap().join("\n")
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

fn forward(
    stream: impl Read + Send + 'static,
    tx: mpsc::Sender<String>,
    log: Arc<Mutex<Vec<String>>>,
) {
    thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            log.lock().unwrap().push(line.clone());
            if tx.send(line).is_err() {
                break;
            }
        }
    });
}

/// A loopback port nothing listens on right now. The caller binds it moments
/// later; the window for another process to take it is small.
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("bind an ephemeral loopback port")
        .port()
}

/// The CPU time this process has used across all its threads, as `ps`
/// reports it: to the second on Linux, to the hundredth on macOS.
pub fn own_cpu_time() -> Duration {
    let output = Command::new("ps")
        .args(["-o", "time=", "-p", &std::process::id().to_string()])
        .output()
        .expect("run ps for this process's CPU time");
    let text = String::from_utf8_lossy(&output.stdout);
    parse_cpu_time(text.trim())
        .unwrap_or_else(|| panic!("ps printed a CPU time that is not [[dd-]hh:]mm:ss: {text:?}"))
}

/// `ps`'s `[[dd-]hh:]mm:ss[.ff]` CPU time.
fn parse_cpu_time(text: &str) -> Option<Duration> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().ok()?, clock),
        None => (0, text),
    };
    let mut fields = clock.rsplit(':');
    let seconds: f64 = fields.next()?.parse().ok()?;
    let mut minutes = 0;
    for (place, field) in fields.enumerate() {
        let value: u64 = field.parse().ok()?;
        minutes += match place {
            0 => value,
            1 => value * 60,
            _ => return None,
        };
    }
    Some(Duration::from_secs(days * 86_400 + minutes * 60) + Duration::from_secs_f64(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_reads_linux_and_macos_ps_formats() {
        assert_eq!(parse_cpu_time("00:01:35"), Some(Duration::from_secs(95)));
        assert_eq!(
            parse_cpu_time("1-02:00:01"),
            Some(Duration::from_secs(93_601))
        );
        assert_eq!(
            parse_cpu_time("1:02.50"),
            Some(Duration::from_millis(62_500))
        );
        assert_eq!(parse_cpu_time("not a time"), None);
    }
}
