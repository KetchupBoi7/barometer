//! Shows readings as the user's activity in Discord, which has to run on this
//! PC. The user makes an application at discord.com/developers and enters its
//! number; its name is what Discord shows.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::{json, log, note};

/// Discord accepts five changes in twenty seconds.
const PAUSE: Duration = Duration::from_secs(15);
const AGAIN: Duration = Duration::from_secs(30);
const HELLO: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

pub struct Discord {
    app: String,
    lines: Sender<[String; 2]>,
}

impl Discord {
    /// The thread ends together with this.
    pub fn start(app: String) -> Self {
        let (lines, receiver) = mpsc::channel();
        let id = app.clone();
        std::thread::spawn(move || run(&id, &receiver));
        Self { app, lines }
    }

    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn show(&self, lines: [String; 2]) {
        let _ = self.lines.send(lines);
    }
}

fn run(app: &str, lines: &Receiver<[String; 2]>) {
    let mut told = false;
    while lines.recv().is_ok() {
        let result = connect().and_then(|mut pipe| follow(&mut pipe, app, lines));
        match result {
            Ok(()) => return,
            Err(error) if !told => {
                note!("Discord can't be reached: {error}");
                told = true;
            }
            Err(error) => log!("Discord can't be reached: {error}"),
        }
        std::thread::sleep(AGAIN);
    }
}

fn connect() -> Result<File> {
    let open = |number| {
        let name = format!(r"\\.\pipe\discord-ipc-{number}");
        OpenOptions::new().read(true).write(true).open(name)
    };
    (0..10)
        .find_map(|number| open(number).ok())
        .ok_or_else(|| Error::from(ErrorKind::NotFound))
}

fn send(pipe: &mut impl Write, kind: u32, text: &str) -> Result<()> {
    let mut frame = kind.to_le_bytes().to_vec();
    frame.extend((text.len() as u32).to_le_bytes());
    frame.extend(text.bytes());
    // In one piece, because a pipe keeps pieces apart.
    pipe.write_all(&frame)
}

/// Waits for an answer, and returns it unless it is a refusal.
fn receive(pipe: &mut (impl Read + Write)) -> Result<String> {
    loop {
        let mut header = [0; 8];
        pipe.read_exact(&mut header)?;
        let [a, b, c, d, e, f, g, h] = header;
        let kind = u32::from_le_bytes([a, b, c, d]);
        let size = u32::from_le_bytes([e, f, g, h]);
        if size > 1 << 20 {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut text = vec![0; size as usize];
        pipe.read_exact(&mut text)?;
        let text = String::from_utf8_lossy(&text).into_owned();
        match kind {
            FRAME => return Ok(text),
            PING => send(pipe, PONG, &text)?,
            CLOSE => return Err(Error::other(text)),
            _ => {}
        }
    }
}

fn follow(pipe: &mut (impl Read + Write), app: &str, lines: &Receiver<[String; 2]>) -> Result<()> {
    let hello = format!("{{\"v\": 1, \"client_id\": {}}}", json::quote(app));
    send(pipe, HELLO, &hello)?;
    receive(pipe)?;
    let mut shown = [String::new(), String::new()];
    let mut next = Instant::now();
    let mut count = 0;
    while let Ok(latest) = lines.recv() {
        let latest = lines.try_iter().last().unwrap_or(latest);
        if latest == shown || Instant::now() < next {
            continue;
        }
        count += 1;
        send(pipe, FRAME, &activity(Some(&latest), count))?;
        let answer = receive(pipe)?;
        if count == 1 && answer.contains("\"ERROR\"") {
            note!("Discord didn't take it: {answer}");
        }
        shown = latest;
        next = Instant::now() + PAUSE;
    }
    // Turned off, so it shouldn't stay there.
    send(pipe, FRAME, &activity(None, count + 1))
}

fn activity(lines: Option<&[String; 2]>, number: u32) -> String {
    let activity = lines.map_or("null".into(), |lines| {
        // Discord wants between 2 and 128 letters.
        let good = |line: &&String| line.chars().count() >= 2;
        let part = |name: &str, line: &String| {
            Some(line).filter(good).map(|line| {
                let short: String = line.chars().take(128).collect();
                format!("\"{name}\": {}", json::quote(&short))
            })
        };
        let parts = [part("details", &lines[0]), part("state", &lines[1])];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        format!("{{{}}}", parts.join(", "))
    });
    format!(
        "{{\"cmd\": \"SET_ACTIVITY\", \"args\": {{\"pid\": {}, \"activity\": {activity}}}, \
         \"nonce\": \"{number}\"}}",
        std::process::id()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Discord's answers, and what it was sent.
    struct Pipe {
        answers: Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Read for Pipe {
        fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
            self.answers.read(buffer)
        }
    }

    impl Write for Pipe {
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            self.sent.extend(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn says_hello_and_sets_an_activity() {
        let mut answers = Vec::new();
        for (kind, text) in [(PING, "x"), (FRAME, "{\"evt\": \"READY\"}"), (FRAME, "{}")] {
            send(&mut answers, kind, text).unwrap();
        }
        let mut pipe = Pipe {
            answers: Cursor::new(answers),
            sent: Vec::new(),
        };
        let (sender, lines) = mpsc::channel();
        sender.send(["CPU 45%".into(), "R".into()]).unwrap();
        drop(sender);
        follow(&mut pipe, "123", &lines).unwrap();

        let mut sent = Vec::new();
        let mut rest = pipe.sent.as_slice();
        while let Some((header, after)) = rest.split_first_chunk::<8>() {
            let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            let (text, after) = after.split_at(size as usize);
            sent.push((header[0], String::from_utf8(text.to_vec()).unwrap()));
            rest = after;
        }
        let kinds: Vec<u8> = sent.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [0, 4, 1, 1]);
        for index in [0, 2, 3] {
            assert!(
                json::object(sent[index].1.as_bytes()).is_some(),
                "{}",
                sent[index].1
            );
        }
        assert!(sent[2].1.contains("\"details\": \"CPU 45%\"}"));
        assert!(sent[3].1.contains("\"activity\": null"));
    }

    #[test]
    fn hears_a_refusal() {
        let mut answers = Vec::new();
        send(&mut answers, CLOSE, "Invalid Client ID").unwrap();
        let mut pipe = Pipe {
            answers: Cursor::new(answers),
            sent: Vec::new(),
        };
        let error = receive(&mut pipe).unwrap_err();
        assert!(error.to_string().contains("Invalid Client ID"));
    }
}
