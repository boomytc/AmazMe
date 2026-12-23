use crate::Signal;
use async_channel::Sender;
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
};

pub struct Link {
    writer: Option<mpsc::Sender<Value>>,
    child: Child,
}
impl Link {
    pub fn open(events: Sender<Signal>, epoch: u64) -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let contents = exe
            .parent()
            .and_then(Path::parent)
            .ok_or(io::ErrorKind::NotFound)?;
        let (root, script) = if contents.ends_with("Contents") {
            (contents.join("Resources"), "scripts/desktop.mjs")
        } else {
            // Direct cargo run from the crate directory.
            (
                std::env::current_dir()?.join("../roam"),
                "scripts/desktop.ts",
            )
        };
        if !root.join(script).is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
        let node = std::env::var_os("AMAZME_NODE")
            .map(Into::into)
            .or_else(|| {
                [
                    "/opt/homebrew/opt/node@26/bin/node",
                    "/opt/homebrew/bin/node",
                    "/usr/local/bin/node",
                ]
                .iter()
                .map(Path::new)
                .find(|p| p.is_file())
                .map(Path::to_owned)
            })
            .ok_or(io::ErrorKind::NotFound)?;
        let mut child = Command::new(node)
            .current_dir(root)
            .args([
                "--conditions=source",
                "--disable-warning=ExperimentalWarning",
                script,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (writer, rx) = mpsc::channel::<Value>();
        thread::spawn(move || {
            for cmd in rx {
                if serde_json::to_writer(&mut stdin, &cmd).is_err()
                    || stdin.write_all(b"\n").is_err()
                    || stdin.flush().is_err()
                {
                    break;
                }
            }
        });
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let signal = if let Ok(event) = serde_json::from_str(&line) {
                    Signal::Service(epoch, event)
                } else if let Ok(event) = serde_json::from_str(&line) {
                    Signal::Notice(epoch, event)
                } else {
                    break;
                };
                if events.send_blocking(signal).is_err() {
                    return;
                }
            }
            let _ = events.send_blocking(Signal::Disconnected(epoch));
        });
        Ok(Self {
            writer: Some(writer),
            child,
        })
    }
    pub fn send(&self, message: Value) -> bool {
        self.writer
            .as_ref()
            .is_some_and(|tx| tx.send(message).is_ok())
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        // EOF lets the service cancel this window's login and release its watchers.
        self.writer.take();
        for _ in 0..30 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
