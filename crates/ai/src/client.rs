//! Runs the helper program and talks to it.

use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};

use crate::protocol::{Event, Request};

pub struct Helper {
    child: Child,
    input: Option<ChildStdin>,
    events: Receiver<Event>,
}

impl Helper {
    /// The helper lies next to the program. `None` if it was not installed, or does not exist for
    /// this system.
    pub fn program() -> Option<PathBuf> {
        let name = format!("raw-developer-ai{}", std::env::consts::EXE_SUFFIX);
        let path = std::env::current_exe().ok()?.with_file_name(name);
        path.is_file().then_some(path)
    }

    /// `models` is the folder the model is stored in. `wake` is called after every event.
    pub fn start(
        program: &Path,
        models: &Path,
        gpu: bool,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command
            .arg("--models")
            .arg(models)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if !gpu {
            command.arg("--cpu");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Without a console window.
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or_else(|| io::Error::other("no output"))?;
        let (sender, events) = channel();
        std::thread::Builder::new().name("ai".into()).spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                // Libraries sometimes print something of their own.
                let Ok(event) = serde_json::from_str(&line) else { continue };
                if sender.send(event).is_err() {
                    return;
                }
                wake();
            }
            let _ = sender.send(Event::Ended);
            wake();
        })?;
        Ok(Self { child, input, events })
    }

    /// Errors show up as [`Event::Ended`].
    pub fn send(&mut self, request: &Request) {
        if let (Some(input), Ok(line)) = (&mut self.input, serde_json::to_string(request)) {
            let _ = writeln!(input, "{line}").and_then(|()| input.flush());
        }
    }

    /// Waits for the next event.
    pub fn wait(&self) -> Event {
        self.events.recv().unwrap_or(Event::Ended)
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Helper {
    /// Nothing it does has to be finished, a started download continues next time.
    fn drop(&mut self) {
        self.input = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
