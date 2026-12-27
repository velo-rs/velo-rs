//! Connects the tools on a computer to the unit's web page.
//!
//! The page is encrypted. The unit has signed its certificate itself, because no authority confirms who has a number in
//! somebody's home network. So whoever only listens learns nothing, not even the code. But who is at the other end is known only
//! from the address, as in a browser that one has told to go on.
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::fmt;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// What the unit shows under Settings, Web page: https://NUMBER/CODE.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    /// The number, or a name.
    host: String,
    /// Only with the simulator and the emulator.
    port: Option<u16>,
    secure: Option<bool>,
    pub code: String,
}

impl Address {
    /// As the unit shows it, with or without what comes before the number.
    pub fn new(text: &str) -> Option<Self> {
        let (secure, rest) = split(text.trim());
        let (host, code) = rest.trim_end_matches('/').split_once('/')?;
        let (host, port) = match host.rsplit_once(':') {
            Some((h, p)) if !h.ends_with(':') && !p.ends_with(']') => (h, Some(p.parse().ok()?)),
            _ => (host, None),
        };
        (!host.is_empty() && !code.is_empty()).then(|| Self { host: host.into(), port, secure, code: code.into() })
    }
    /// Whether somebody means the address of a unit, and not the name of a region.
    pub fn looks_like_one(text: &str) -> bool {
        let (secure, rest) = split(text);
        let host = rest.split(['/', ':']).next().unwrap_or("");
        secure.is_some() || host == "localhost" || host.parse::<std::net::IpAddr>().is_ok()
    }
    /// For the line `Host`.
    pub fn host(&self) -> String {
        self.port.map_or(self.host.clone(), |p| format!("{}:{p}", self.host))
    }
    /// Units had a page without encryption before. If the address does not insist on it, and nothing is there that encrypts,
    /// it goes on without: an update makes the one kind into the other while `ota` waits for it.
    pub fn connect(&self, wait: Duration) -> Result<Line> {
        match (self.port, self.secure) {
            (Some(p), secure) => self.line(p, secure == Some(true), wait),
            (None, Some(true)) => self.line(443, true, wait).map_err(|e| match e.kind() {
                ErrorKind::ConnectionRefused => Error::new(e.kind(), "nothing answers there. Is the web page on? An older version needs its address without https://"),
                _ => e,
            }),
            (None, _) => match self.line(443, true, wait) {
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => self.line(80, false, wait),
                r => r,
            },
        }
    }
    fn line(&self, port: u16, secure: bool, wait: Duration) -> Result<Line> {
        let to = (self.host.trim_matches(['[', ']']), port).to_socket_addrs()?.next().ok_or(ErrorKind::NotFound)?;
        let s = TcpStream::connect_timeout(&to, wait)?;
        s.set_nodelay(true)?;
        if !secure {
            return Ok(Line::Plain(s));
        }
        let name = ServerName::try_from(self.host.trim_matches(['[', ']']).to_string()).map_err(Error::other)?;
        Ok(Line::Secure(Box::new(StreamOwned::new(ClientConnection::new(config(), name).map_err(Error::other)?, s))))
    }
}
fn split(text: &str) -> (Option<bool>, &str) {
    match (text.strip_prefix("https://"), text.strip_prefix("http://")) {
        (Some(rest), _) => (Some(true), rest),
        (_, Some(rest)) => (Some(false), rest),
        _ => (None, text),
    }
}
impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let scheme = match self.secure {
            Some(true) => "https://",
            Some(false) => "http://",
            None => "",
        };
        write!(f, "{scheme}{}/{}", self.host(), self.code)
    }
}

/// A connection to the unit.
pub enum Line {
    Plain(TcpStream),
    Secure(Box<StreamOwned<ClientConnection, TcpStream>>),
}
impl Line {
    pub fn timeouts(&self, read: Duration, write: Duration) -> Result<()> {
        let s = match self {
            Line::Plain(s) => s,
            Line::Secure(s) => &s.sock,
        };
        s.set_read_timeout(Some(read))?;
        s.set_write_timeout(Some(write))
    }
}
impl Read for Line {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        match self {
            Line::Plain(s) => s.read(b),
            Line::Secure(s) => s.read(b),
        }
    }
}
impl Write for Line {
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        match self {
            Line::Plain(s) => s.write(b),
            Line::Secure(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> Result<()> {
        match self {
            Line::Plain(s) => s.flush(),
            Line::Secure(s) => s.flush(),
        }
    }
}

/// It is deprecated for having nothing against the quantum computers of the future. The unit has nothing against them either.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}
/// One for all connections, because it remembers how to go on with the last one.
fn config() -> Arc<ClientConfig> {
    static ONE: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    ONE.get_or_init(|| {
        let provider = provider();
        let c = ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().expect("ring has them");
        Arc::new(c.dangerous().with_custom_certificate_verifier(Arc::new(Itself(provider))).with_no_client_auth())
    })
    .clone()
}
/// Takes a certificate that nobody vouches for. That the other end has the key belonging to it is checked nevertheless.
#[derive(Debug)]
struct Itself(Arc<CryptoProvider>);
impl ServerCertVerifier for Itself {
    fn verify_server_cert(&self, _: &CertificateDer, _: &[CertificateDer], _: &ServerName, _: &[u8], _: UnixTime) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use debug_page::{Cipher, Door, Hub};
    use rustls::{ServerConfig, ServerConnection};
    use std::mem::ManuallyDrop;
    use std::net::TcpListener;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    /// Signed by itself, for 127.0.0.1. Both were made for this test, and nothing else uses them.
    const OWN: &str = "\
        3082018a30820130a00302010202143b81d8f1fac0b96de7640658edcfde4726b1818b300a06082a8648ce3d04030230123110300e06035504030c07\
        76656c6f2d7273301e170d3139303130313030303030305a170d3439313233313233353935395a30123110300e06035504030c0776656c6f2d727330\
        59301306072a8648ce3d020106082a8648ce3d03010703420004b815d6a5f44d9408af26e340a1541fed7dc17dbe5b17ac8d458ad420152d2e162d01\
        39114e365152d02931d9103c9ab6d00d08a7c6ea3c53363514516d397cfda3643062301d0603551d0e04160414b3f914b954cbbadb6d6709de744b54\
        ab5b1fefe9301f0603551d23041830168014b3f914b954cbbadb6d6709de744b54ab5b1fefe9300f0603551d130101ff040530030101ff300f060355\
        1d110408300687047f000001300a06082a8648ce3d0403020348003045022100922e4239643bc9e86222451c46fbccfc25937c1d2e621cae47794967\
        005b23470220588e5c08c22f98aee68051f6b34fdece1cee30ea4d1b9353a3cc0b19086e1421";
    const KEY: &str = "\
        308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b0201010420407201d8328706aa18a84b227e424ca4442b4736ab9856ef\
        dc393915c443c794a14403420004b815d6a5f44d9408af26e340a1541fed7dc17dbe5b17ac8d458ad420152d2e162d0139114e365152d02931d9103c\
        9ab6d00d08a7c6ea3c53363514516d397cfd";

    /// What the firmware does with Mbed TLS.
    struct Server(ServerConnection, ManuallyDrop<TcpStream>, usize);
    impl Server {
        /// It takes all there is from the socket: a question can come along with the end of the agreement.
        fn look(&mut self) {
            self.2 = self.0.process_new_packets().map_or(0, |s| s.plaintext_bytes_to_read());
        }
    }
    impl Cipher for Server {
        fn read(&mut self, b: &mut [u8]) -> Result<usize> {
            let n = rustls::Stream::new(&mut self.0, &mut *self.1).read(b);
            self.look();
            n
        }
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            rustls::Stream::new(&mut self.0, &mut *self.1).write(b)
        }
        fn waiting(&self) -> bool {
            self.2 > 0
        }
        fn close(&mut self) {
            self.0.send_close_notify();
            let _ = self.0.complete_io(&mut *self.1);
        }
    }
    fn door(l: TcpListener) -> Door {
        let bytes = |t: &str| t.as_bytes().chunks(2).map(|h| u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap()).collect::<Vec<u8>>();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(bytes(KEY));
        let c = ServerConfig::builder_with_provider(provider()).with_protocol_versions(&[&rustls::version::TLS12]).unwrap();
        let c = Arc::new(c.with_no_client_auth().with_single_cert(vec![bytes(OWN).into()], key.into()).unwrap());
        let lock = move |s: &TcpStream| {
            let mut t = Server(ServerConnection::new(c.clone()).unwrap(), ManuallyDrop::new(unsafe { TcpStream::from_raw_fd(s.as_raw_fd()) }), 0);
            while t.0.is_handshaking() {
                t.0.complete_io(&mut *t.1)?;
            }
            t.look();
            Ok(Box::new(t) as Box<dyn Cipher>)
        };
        Door { listener: l, lock: Some(Box::new(lock)), old: None }
    }

    #[test]
    fn an_address_as_the_unit_shows_it() {
        for a in ["https://192.0.2.7/123456", "https://192.0.2.7/123456/", " https://192.0.2.7/123456\n"] {
            assert_eq!(Address::new(a).unwrap().to_string(), "https://192.0.2.7/123456");
        }
        // Typed without its beginning, or from an older version.
        assert_eq!(Address::new("192.0.2.7/123456").unwrap(), Address { host: "192.0.2.7".into(), port: None, secure: None, code: "123456".into() });
        assert_eq!(Address::new("http://127.0.0.1:8180/sim/").unwrap(), Address { host: "127.0.0.1".into(), port: Some(8180), secure: Some(false), code: "sim".into() });
        assert_eq!(Address::new("https://[fe80::1]/1").unwrap().host(), "[fe80::1]");
        assert_eq!(Address::new("https://[fe80::1]:8443/1").unwrap().port, Some(8443));
        for bad in ["https://192.0.2.7", "https://192.0.2.7/", "https:///123456", "192.0.2.7:x/1", ""] {
            assert_eq!(Address::new(bad), None, "{bad}");
        }
        for (w, yes) in [("https://192.0.2.7/1", true), ("http://unit/1", true), ("192.0.2.7", true), ("192.0.2.7:80/1", true), ("localhost:8180/sim", true), ("rhone-alpes", false), ("Savoie", false)] {
            assert_eq!(Address::looks_like_one(w), yes, "{w}");
        }
    }

    #[test]
    fn encrypted_from_end_to_end() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (hub, stop) = (Arc::new(Hub::default()), Arc::new(AtomicBool::new(false)));
        hub.version("velo-rs test".into());
        let t = std::thread::spawn({
            let stop = stop.clone();
            move || debug_page::serve(door(l), "123456", hub, stop, || {}).unwrap()
        });
        let to = |scheme: &str| Address::new(&format!("{scheme}127.0.0.1:{port}/123456")).unwrap();
        let says = |a: &Address, extra: &str| -> Result<String> {
            let mut s = a.connect(Duration::from_secs(2))?;
            s.timeouts(Duration::from_secs(5), Duration::from_secs(5))?;
            write!(s, "GET /{}/version HTTP/1.1\r\nHost: {}\r\n{extra}\r\n", a.code, a.host())?;
            let mut b = String::new();
            // It says goodbye. Without that, this would be an error: somebody could have cut the answer short.
            s.read_to_string(&mut b)?;
            Ok(b)
        };
        for _ in 0..3 {
            assert!(says(&to("https://"), "").unwrap().ends_with("velo-rs test"));
        }
        // Pages from elsewhere are kept out by where they come from, and that is https now.
        assert!(says(&to("https://"), &format!("Origin: https://127.0.0.1:{port}\r\n")).unwrap().starts_with("HTTP/1.1 200"));
        assert!(says(&to("https://"), &format!("Origin: http://127.0.0.1:{port}\r\n")).unwrap().starts_with("HTTP/1.1 403"));
        // Without encryption there is no answer at this port, and nothing of the page.
        assert!(!says(&to("http://"), "").is_ok_and(|r| r.contains("velo-rs")));
        // Whoever connects and says nothing keeps nobody waiting.
        let _silent: Vec<_> = (0..3).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        let began = std::time::Instant::now();
        assert!(says(&to("https://"), "").unwrap().ends_with("velo-rs test"));
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        stop.store(true, Relaxed);
        t.join().unwrap();
    }
}
