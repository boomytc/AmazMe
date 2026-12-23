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
    writer: mpsc::Sender<Value>,
    child: Child,
}
impl Link {
    pub fn open(events: Sender<Signal>, epoch: u64) -> io::Result<Self> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../roam");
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
                "scripts/desktop.ts",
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
        Ok(Self { writer, child })
    }
    pub fn send(&self, message: Value) -> bool {
        self.writer.send(message).is_ok()
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
