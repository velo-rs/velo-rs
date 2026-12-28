//! A connection to a visitor. On the unit it is encrypted, by what the firmware brings along (`tls.rs` there). In the simulator
//! and in the tests it is not: there it never leaves the computer.
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// The encryption of one connection. It uses the socket for as long as the `Link` has both.
pub trait Cipher {
    fn read(&mut self, b: &mut [u8]) -> Result<usize>;
    fn write(&mut self, b: &[u8]) -> Result<usize>;
    /// Whether something has arrived that nobody has read yet, though the socket has nothing more.
    fn waiting(&self) -> bool;
    /// Tells the visitor that this was all, and not that somebody has cut the connection.
    fn close(&mut self);
}
/// Agrees with a visitor on the encryption, once the first bytes have come.
pub type Lock = Box<dyn Fn(&TcpStream) -> Result<Box<dyn Cipher>>>;

/// Where visitors come in.
pub struct Door {
    pub listener: TcpListener,
    pub lock: Option<Lock>,
    /// Where they came in before the page was encrypted. A browser goes there if one types the address without `https`.
    pub old: Option<TcpListener>,
}
impl From<TcpListener> for Door {
    fn from(listener: TcpListener) -> Self {
        Door { listener, lock: None, old: None }
    }
}

/// So many stay connected. Each takes 30 KB when it is encrypted, and a socket.
pub const GUESTS: usize = 3;
/// A visitor who asks for nothing more is let go after this.
const IDLE: Duration = Duration::from_secs(20);

pub struct Link {
    // Before the socket, which it still needs for its goodbye.
    cipher: Option<Box<dyn Cipher>>,
    s: TcpStream,
    /// After this answer the visitor may ask for something else.
    pub keep: bool,
    pub since: Instant,
}
impl Link {
    pub fn new(s: TcpStream) -> Result<Self> {
        s.set_nodelay(true)?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        s.set_nonblocking(true)?;
        Ok(Link { cipher: None, s, keep: false, since: Instant::now() })
    }
    pub fn secure(&self) -> bool {
        self.cipher.is_some()
    }
    pub fn peer_addr(&self) -> Result<SocketAddr> {
        self.s.peer_addr()
    }
    pub fn set_read_timeout(&self, t: Option<Duration>) -> Result<()> {
        self.s.set_read_timeout(t)
    }
    /// Whether there is something to read, without waiting for it. An error means that the visitor has left.
    pub fn ready(&self) -> Result<bool> {
        if self.cipher.as_ref().is_some_and(|c| c.waiting()) {
            return Ok(true);
        }
        match self.s.peek(&mut [0]) {
            Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::WouldBlock && self.since.elapsed() < IDLE => Ok(false),
            Err(e) => Err(e),
        }
    }
    /// From here on a read waits for what is to come, or from `false` on nobody waits.
    pub fn wait(&self, on: bool) -> Result<()> {
        self.s.set_nonblocking(!on)?;
        self.s.set_read_timeout(on.then_some(Duration::from_secs(2)))
    }
    /// Agrees on the encryption, if that is still to be done. False if it was done before.
    pub fn agree(&mut self, lock: Option<&Lock>) -> Result<bool> {
        match lock {
            Some(lock) if self.cipher.is_none() => {
                self.cipher = Some(lock(&self.s)?);
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}
impl Read for Link {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        match &mut self.cipher {
            Some(c) => c.read(b),
            None => self.s.read(b),
        }
    }
}
impl Write for Link {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        match &mut self.cipher {
            Some(c) => c.write(b),
            None => self.s.write(b),
        }
    }
    fn flush(&mut self) -> Result<()> {
        self.s.flush()
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        if let Some(c) = &mut self.cipher {
            c.close();
        }
    }
}

/// Sends a visitor of the old address to the new one. What they asked for is not looked at: it came for everybody to read.
pub fn forward(mut s: TcpStream, allowed: impl Fn(&str) -> bool) -> Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    s.set_write_timeout(Some(Duration::from_millis(500)))?;
    let (mut head, mut part, began) = (Vec::new(), [0; 512], Instant::now());
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut part)?;
        if n == 0 || head.len() > 4096 || began.elapsed() > Duration::from_secs(1) {
            return Err(Error::from(ErrorKind::InvalidData));
        }
        head.extend_from_slice(&part[..n]);
    }
    let head = String::from_utf8_lossy(&head);
    let path = head.split(' ').nth(1).filter(|p| p.starts_with('/') && !p.starts_with("//") && p.bytes().all(|b| b.is_ascii_graphic()));
    let host = super::header(&head, "host").map(|h| h.rsplit_once(':').filter(|(n, p)| !n.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).map_or(h, |(n, _)| n));
    let (Some(path), Some(host), true) = (path, host, allowed(&head)) else {
        return s.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    };
    let text = "Write https:// before the address.\n";
    let to = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: https://{host}{path}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    s.write_all(to.as_bytes())
}
