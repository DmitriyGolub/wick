//! A WebSocket client small enough for the `DevTools` protocol: RFC 6455 text frames over a plain
//! TCP connection to Chrome on this machine. No TLS and no extensions; Chrome never needs them
//! on `127.0.0.1`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;

const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;
const FINAL: u8 = 0x80;
const MASKED: u8 = 0x80;
/// Screenshots of large pages come as one message of several megabytes; more is a broken peer.
const MESSAGE_LIMIT: usize = 64 * 1024 * 1024;

pub struct Socket {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    seed: u64,
}

/// What one read gave: a whole message, or nothing before the time ran out.
pub enum Received {
    Message(String),
    Nothing,
}

impl Socket {
    /// Opens `ws://host:port/path` and does the opening handshake.
    pub fn connect(port: u16, path: &str) -> Result<Self, String> {
        let address = format!("127.0.0.1:{port}");
        let stream = TcpStream::connect_timeout(
            &address
                .parse()
                .map_err(|error| format!("bad address {address}: {error}"))?,
            Duration::from_secs(5),
        )
        .map_err(|error| format!("cannot reach the browser on {address}: {error}"))?;
        let _ = stream.set_nodelay(true);
        let writer = stream
            .try_clone()
            .map_err(|error| format!("browser connection: {error}"))?;
        let mut socket = Self {
            reader: BufReader::new(stream),
            writer,
            seed: seed(),
        };
        socket.handshake(port, path)?;
        Ok(socket)
    }

    fn handshake(&mut self, port: u16, path: &str) -> Result<(), String> {
        let key =
            base64::engine::general_purpose::STANDARD.encode(self.next_random().to_le_bytes());
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        self.writer
            .write_all(request.as_bytes())
            .map_err(|error| format!("browser handshake: {error}"))?;
        self.set_timeout(Some(Duration::from_secs(5)));
        let mut status = String::new();
        self.reader
            .read_line(&mut status)
            .map_err(|error| format!("browser handshake: {error}"))?;
        if !status.contains(" 101 ") {
            return Err(format!(
                "the browser refused the connection: {}",
                status.trim()
            ));
        }
        loop {
            let mut header = String::new();
            let read = self
                .reader
                .read_line(&mut header)
                .map_err(|error| format!("browser handshake: {error}"))?;
            if read == 0 || header == "\r\n" {
                return Ok(());
            }
        }
    }

    pub fn set_timeout(&self, timeout: Option<Duration>) {
        let _ = self.writer.set_read_timeout(timeout);
    }

    pub fn send(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(TEXT, text.as_bytes())
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(FINAL | opcode);
        let length = payload.len();
        if length < 126 {
            frame.push(MASKED | u8::try_from(length).unwrap_or(0));
        } else if let Ok(short) = u16::try_from(length) {
            frame.push(MASKED | 0x7E);
            frame.extend_from_slice(&short.to_be_bytes());
        } else {
            frame.push(MASKED | 127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
        let mask = u32::try_from(self.next_random() >> 32)
            .unwrap_or_default()
            .to_be_bytes();
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % 4]),
        );
        self.writer
            .write_all(&frame)
            .map_err(|error| format!("the browser connection broke: {error}"))
    }

    /// Reads one message, answering pings on the way; `Nothing` when the timeout set before
    /// passes with no data at all.
    pub fn receive(&mut self) -> Result<Received, String> {
        let mut message = Vec::new();
        loop {
            let mut head = [0u8; 2];
            match self.reader.read_exact(&mut head) {
                Ok(()) => {}
                Err(error)
                    if message.is_empty()
                        && matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                {
                    return Ok(Received::Nothing);
                }
                Err(error) => return Err(format!("the browser connection broke: {error}")),
            }
            let payload = self.read_payload(head[1])?;
            match head[0] & 0x0F {
                PING => self.send_frame(PONG, &payload)?,
                PONG => {}
                CLOSE => return Err("the browser closed the connection".into()),
                TEXT | BINARY | 0 => {
                    message.extend_from_slice(&payload);
                    if message.len() > MESSAGE_LIMIT {
                        return Err("the browser sent a message too large to read".into());
                    }
                    if head[0] & FINAL != 0 {
                        return Ok(Received::Message(
                            String::from_utf8_lossy(&message).into_owned(),
                        ));
                    }
                }
                other => return Err(format!("the browser sent an unknown frame {other}")),
            }
        }
    }

    fn read_payload(&mut self, second: u8) -> Result<Vec<u8>, String> {
        let broke = |error: std::io::Error| format!("the browser connection broke: {error}");
        self.set_timeout(Some(Duration::from_secs(30)));
        let length = match second & 0x7F {
            126 => {
                let mut bytes = [0u8; 2];
                self.reader.read_exact(&mut bytes).map_err(broke)?;
                usize::from(u16::from_be_bytes(bytes))
            }
            127 => {
                let mut bytes = [0u8; 8];
                self.reader.read_exact(&mut bytes).map_err(broke)?;
                usize::try_from(u64::from_be_bytes(bytes)).unwrap_or(usize::MAX)
            }
            short => usize::from(short),
        };
        if length > MESSAGE_LIMIT {
            return Err("the browser sent a message too large to read".into());
        }
        let mask = if second & MASKED == 0 {
            None
        } else {
            let mut bytes = [0u8; 4];
            self.reader.read_exact(&mut bytes).map_err(broke)?;
            Some(bytes)
        };
        let mut payload = vec![0u8; length];
        self.reader.read_exact(&mut payload).map_err(broke)?;
        if let Some(mask) = mask {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
        }
        Ok(payload)
    }

    /// Masks need not be secret on a local connection, only different: xorshift will do.
    fn next_random(&mut self) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }
}

fn seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(1) | 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn server_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mut frame = vec![FINAL | opcode];
        if payload.len() < 126 {
            frame.push(u8::try_from(payload.len()).unwrap());
        } else {
            frame.push(126);
            frame.extend_from_slice(&u16::try_from(payload.len()).unwrap().to_be_bytes());
        }
        frame.extend_from_slice(payload);
        frame
    }

    #[test]
    fn talks_to_a_server_through_masked_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
            assert!(line.starts_with("GET /devtools/browser/x HTTP/1.1"));
            writer
                .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n")
                .unwrap();
            let mut head = [0u8; 2];
            reader.read_exact(&mut head).unwrap();
            assert_eq!(head[1] & MASKED, MASKED);
            let length = usize::from(head[1] & 0x7F);
            let mut mask = [0u8; 4];
            reader.read_exact(&mut mask).unwrap();
            let mut payload = vec![0u8; length];
            reader.read_exact(&mut payload).unwrap();
            let text: Vec<u8> = payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % 4])
                .collect();
            assert_eq!(text, b"{\"id\":1}");
            writer.write_all(&server_frame(PING, b"")).unwrap();
            let long = "x".repeat(300);
            writer
                .write_all(&server_frame(TEXT, long.as_bytes()))
                .unwrap();
        });
        let mut socket = Socket::connect(port, "/devtools/browser/x").unwrap();
        socket.send("{\"id\":1}").unwrap();
        socket.set_timeout(Some(Duration::from_secs(5)));
        let Received::Message(text) = socket.receive().unwrap() else {
            panic!("no message")
        };
        assert_eq!(text.len(), 300);
        server.join().unwrap();
    }
}
