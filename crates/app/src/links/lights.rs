//! Lets the lights of keyboards, fans and the like show how hot the PC is,
//! through OpenRGB, which has to run with its SDK server on.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use barometer_core::color::Color;
use barometer_core::openrgb::{self as protocol, Header};

use crate::{log, note};

const PATIENCE: Duration = Duration::from_secs(3);
/// OpenRGB may be started at any time.
const AGAIN: Duration = Duration::from_secs(30);
/// Far more than the description of any device needs.
const LARGEST: u32 = 4 << 20;

pub struct Lights {
    colors: Sender<Color>,
}

impl Lights {
    /// The thread ends together with this.
    pub fn start() -> Self {
        let (colors, receiver) = mpsc::channel();
        std::thread::spawn(move || run(&receiver));
        Self { colors }
    }

    pub fn show(&self, color: Color) {
        let _ = self.colors.send(color);
    }
}

fn run(colors: &Receiver<Color>) {
    let mut told = false;
    while let Some(color) = newest(colors, None) {
        let result = connect().and_then(|mut server| follow(&mut server, colors, color));
        match result {
            Ok(()) => return,
            Err(error) if !told => {
                note!("the lights can't be set: {error}");
                told = true;
            }
            Err(error) => log!("the lights can't be set: {error}"),
        }
        std::thread::sleep(AGAIN);
    }
}

/// The latest colour, waiting for one that is different from `shown`. `None`
/// once nobody sends any more.
fn newest(colors: &Receiver<Color>, shown: Option<Color>) -> Option<Color> {
    loop {
        let color = match colors.recv_timeout(Duration::from_secs(3600)) {
            Ok(color) => colors.try_iter().last().unwrap_or(color),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return None,
        };
        if Some(color) != shown {
            return Some(color);
        }
    }
}

fn connect() -> std::io::Result<Server> {
    let place = (Ipv4Addr::LOCALHOST, protocol::PORT).into();
    let stream = TcpStream::connect_timeout(&place, PATIENCE)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.set_nodelay(true)?;
    Ok(Server(stream))
}

struct Server(TcpStream);

impl Server {
    fn send(&mut self, packet: &[u8]) -> std::io::Result<()> {
        self.0.write_all(packet)
    }

    fn ask(&mut self, device: u32, packet: u32) -> std::io::Result<Vec<u8>> {
        self.send(&protocol::packet(device, packet, &[]))?;
        loop {
            let mut header = [0; protocol::HEADER];
            self.0.read_exact(&mut header)?;
            let header = Header::read(&header).filter(|header| header.size <= LARGEST);
            let header = header.ok_or(std::io::ErrorKind::InvalidData)?;
            let mut data = vec![0; header.size as usize];
            self.0.read_exact(&mut data)?;
            // Anything else is news that nobody asked for.
            if (header.packet, header.device) == (packet, device) {
                return Ok(data);
            }
        }
    }
}

/// Returns without an error once nobody wants any lights.
fn follow(server: &mut Server, colors: &Receiver<Color>, first: Color) -> std::io::Result<()> {
    server.send(&protocol::packet(0, protocol::NAME, b"barometer\0"))?;
    let count = server.ask(0, protocol::COUNT)?;
    let count = count
        .first_chunk()
        .map_or(0, |count| u32::from_le_bytes(*count));
    let mut devices = Vec::new();
    for device in 0..count.min(256) {
        let about = server.ask(device, protocol::DEVICE)?;
        if let Some(lights) = protocol::lights(&about).filter(|lights| *lights > 0) {
            server.send(&protocol::packet(device, protocol::TAKE_COLORS, &[]))?;
            devices.push((device, lights));
        }
    }
    log!("devices with lights: {devices:?}");
    let mut color = first;
    loop {
        for (device, lights) in &devices {
            server.send(&protocol::paint(*device, *lights, color))?;
        }
        match newest(colors, Some(color)) {
            Some(next) => color = next,
            None => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Answers like OpenRGB with one device that has two lights.
    fn pretend(listener: &TcpListener) -> Vec<u8> {
        let (mut stream, _) = listener.accept().unwrap();
        let mut device = vec![0; 8];
        for _ in 0..5 {
            device.extend([1, 0, 0]); // Empty names.
        }
        device.extend([0; 2 + 4 + 2]); // No modes and no zones.
        device.extend([2, 0]);
        device.extend([1, 0, 0, 0, 0, 0, 0].repeat(2));
        device.extend([2, 0]);
        loop {
            let mut header = [0; protocol::HEADER];
            stream.read_exact(&mut header).unwrap();
            let header = Header::read(&header).unwrap();
            let mut data = vec![0; header.size as usize];
            stream.read_exact(&mut data).unwrap();
            let answer = match header.packet {
                protocol::COUNT => vec![1, 0, 0, 0],
                protocol::DEVICE => device.clone(),
                protocol::NAME | protocol::TAKE_COLORS => continue,
                _ => return data,
            };
            // Something else in between must not confuse anyone.
            stream.write_all(&protocol::packet(0, 100, &[])).unwrap();
            stream
                .write_all(&protocol::packet(header.device, header.packet, &answer))
                .unwrap();
        }
    }

    #[test]
    fn paints_every_light() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let place = listener.local_addr().unwrap();
        let answers = std::thread::spawn(move || pretend(&listener));
        let mut server = Server(TcpStream::connect(place).unwrap());
        let (sender, colors) = mpsc::channel();
        drop(sender);
        follow(&mut server, &colors, Color::rgb(10, 20, 30)).unwrap();
        let data = answers.join().unwrap();
        assert_eq!(data[4..], [2, 0, 10, 20, 30, 0, 10, 20, 30, 0]);
    }
}
