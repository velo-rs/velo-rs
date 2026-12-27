//! Encrypts the web page, with the library that the downloads use too (Mbed TLS), here as a server.
//!
//! No authority confirms who has a number in somebody's home network. So the unit signs its certificate itself, and a browser
//! warns about that the first time. It remembers the answer for as long as the certificate stays the same. Therefore the key
//! comes from the one that seals the Wi-Fi password, and nothing in the certificate depends on when it is made: with the same
//! number in the network it is the same after every start, and there is nothing more to keep.
use debug_page::{Cipher, Lock};
use esp_idf_svc::sys::*;
use std::ffi::{c_int, c_uchar, c_uint, c_void, CStr};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::mem::ManuallyDrop;
use std::net::{Ipv4Addr, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// First what is cheaper for this chip: see CHACHA20 in sdkconfig.defaults. Every browser has both.
static SUITES: [c_int; 3] = [MBEDTLS_TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256 as _, MBEDTLS_TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256 as _, 0];
/// A visitor has to agree within this: nobody else is served meanwhile.
const AGREE: Duration = Duration::from_secs(6);
/// One piece of at most 16 KB has to arrive within this.
const PIECE: Duration = Duration::from_secs(10);
/// Whoever comes back within a day skips the calculations with the keys.
const AGAIN_S: u32 = 24 * 3600;
/// Fixed, because the unit has no clock before its first position. Apple allows certificates from July 2019 on only 825 days.
const FROM: &CStr = c"20190101000000";
const UNTIL: &CStr = c"20491231235959";
const NAME: &CStr = c"CN=velo-rs";
/// "The certificate of a server" (1.3.6.1.5.5.7.3.1).
static SERVER: [u8; 8] = [0x2b, 6, 1, 5, 5, 7, 3, 1];

/// The hardware random number generator. The radio is on while there is a web page, so it is a true one.
unsafe extern "C" fn random(_: *mut c_void, to: *mut c_uchar, n: usize) -> c_int {
    // SAFETY: the library passes a buffer of `n` bytes.
    unsafe { esp_fill_random(to.cast(), n) };
    0
}
fn ok(r: c_int, what: &str) -> Result<()> {
    if r == 0 { Ok(()) } else { Err(Error::other(format!("{what}: -{:#x}", -r))) }
}
/// Something that follows from the secret, and that says nothing about it.
fn derive(secret: &[u8; 32], label: &[u8]) -> Result<[u8; 32]> {
    let mut to = [0; 32];
    // SAFETY: SHA-256 gives 32 bytes.
    ok(unsafe { mbedtls_md_hmac(mbedtls_md_info_from_type(mbedtls_md_type_t_MBEDTLS_MD_SHA256), secret.as_ptr(), 32, label.as_ptr(), label.len(), to.as_mut_ptr()) }, "derive")?;
    Ok(to)
}

/// The encryption for a page at this number. `secret` stays on the unit.
pub fn lock(secret: &[u8; 32], ip: Ipv4Addr, stop: Arc<AtomicBool>) -> Result<Lock> {
    let server = Server::new(secret, ip)?;
    Ok(Box::new(move |s| Talk::agree(&server, s, &stop).map(|t| t as Box<dyn Cipher>)))
}

/// What all connections share. The library keeps pointers from one part to the other, so it stays where it was made.
struct Server {
    conf: mbedtls_ssl_config,
    cert: mbedtls_x509_crt,
    key: mbedtls_pk_context,
    tickets: mbedtls_ssl_ticket_context,
}
impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, and no connection is left: each holds an `Arc` of this.
        unsafe {
            mbedtls_ssl_config_free(&mut self.conf);
            mbedtls_ssl_ticket_free(&mut self.tickets);
            mbedtls_x509_crt_free(&mut self.cert);
            mbedtls_pk_free(&mut self.key);
        }
    }
}
impl Server {
    fn new(secret: &[u8; 32], ip: Ipv4Addr) -> Result<Arc<Self>> {
        // SAFETY: C structures without references. They are initialized before anything can fail.
        let mut all: Arc<Self> = Arc::new(unsafe { std::mem::zeroed() });
        let Self { conf, cert, key, tickets } = Arc::get_mut(&mut all).unwrap();
        let (conf, cert, key, tickets): (*mut _, *mut _, *mut _, *mut _) = (conf, cert, key, tickets);
        // Without its first bit it is always smaller than the order of the curve, as it has to be.
        let mut private = derive(secret, b"velo-rs web page 1")?;
        private[0] &= 0x7f;
        // SAFETY: the pointers are to the four parts, which live as long as each other and do not move. The rest is copied.
        unsafe {
            mbedtls_ssl_config_init(conf);
            mbedtls_x509_crt_init(cert);
            mbedtls_pk_init(key);
            mbedtls_ssl_ticket_init(tickets);
            ok(mbedtls_pk_setup(key, mbedtls_pk_info_from_type(mbedtls_pk_type_t_MBEDTLS_PK_ECKEY)), "key")?;
            let pair: *mut mbedtls_ecp_keypair = (*key).private_pk_ctx.cast();
            let read = mbedtls_ecp_read_key(mbedtls_ecp_group_id_MBEDTLS_ECP_DP_SECP256R1, pair, private.as_ptr(), private.len());
            mbedtls_platform_zeroize(private.as_mut_ptr().cast(), private.len());
            ok(read, "private key")?;
            ok(mbedtls_ecp_keypair_calc_public(pair, Some(random), null_mut()), "public key")?;
            let der = certificate(secret, key, ip)?;
            ok(mbedtls_x509_crt_parse_der(cert, der.as_ptr(), der.len()), "certificate")?;
            ok(mbedtls_ssl_config_defaults(conf, MBEDTLS_SSL_IS_SERVER as _, MBEDTLS_SSL_TRANSPORT_STREAM as _, MBEDTLS_SSL_PRESET_DEFAULT as _), "defaults")?;
            mbedtls_ssl_conf_rng(conf, Some(random), null_mut());
            mbedtls_ssl_conf_ciphersuites(conf, SUITES.as_ptr());
            ok(mbedtls_ssl_conf_own_cert(conf, cert, key), "own certificate")?;
            ok(mbedtls_ssl_ticket_setup(tickets, Some(random), null_mut(), mbedtls_cipher_type_t_MBEDTLS_CIPHER_CHACHA20_POLY1305, AGAIN_S), "tickets")?;
            mbedtls_ssl_conf_session_tickets_cb(conf, Some(mbedtls_ssl_ticket_write), Some(mbedtls_ssl_ticket_parse), tickets.cast());
        }
        Ok(all)
    }
}

/// For this number in the network, signed with its own key.
fn certificate(secret: &[u8; 32], key: *mut mbedtls_pk_context, ip: Ipv4Addr) -> Result<Vec<u8>> {
    let mut ip = ip.octets();
    // One that has another number has another serial number: browsers refuse two of the same issuer with the same.
    let mut serial = derive(secret, &[&b"velo-rs serial 1"[..], &ip].concat())?;
    serial[0] = serial[0] & 0x3f | 0x40;
    let mut names = mbedtls_x509_san_list::default();
    names.node.type_ = MBEDTLS_X509_SAN_IP_ADDRESS as _;
    names.node.san.unstructured_name = mbedtls_asn1_buf { tag: 0, len: ip.len(), p: ip.as_mut_ptr() };
    let mut server = mbedtls_asn1_sequence::default();
    server.buf = mbedtls_asn1_buf { tag: MBEDTLS_ASN1_OID as _, len: SERVER.len(), p: SERVER.as_ptr().cast_mut() };
    let mut to = vec![0; 1024];
    // SAFETY: everything lives until the end of this function, and `key` is a complete one. The library copies the names and
    // the usage, and only reads what is behind their pointers.
    let n = unsafe {
        let mut w = std::mem::zeroed();
        mbedtls_x509write_crt_init(&mut w);
        mbedtls_x509write_crt_set_version(&mut w, MBEDTLS_X509_CRT_VERSION_3 as _);
        mbedtls_x509write_crt_set_md_alg(&mut w, mbedtls_md_type_t_MBEDTLS_MD_SHA256);
        mbedtls_x509write_crt_set_subject_key(&mut w, key);
        mbedtls_x509write_crt_set_issuer_key(&mut w, key);
        let made = ok(mbedtls_x509write_crt_set_subject_name(&mut w, NAME.as_ptr()), "name")
            .and_then(|_| ok(mbedtls_x509write_crt_set_issuer_name(&mut w, NAME.as_ptr()), "issuer"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_serial_raw(&mut w, serial.as_mut_ptr(), 16), "serial"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_validity(&mut w, FROM.as_ptr(), UNTIL.as_ptr()), "dates"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_basic_constraints(&mut w, 0, -1), "constraints"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_key_usage(&mut w, MBEDTLS_X509_KU_DIGITAL_SIGNATURE as c_uint), "usage"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_ext_key_usage(&mut w, &server), "server usage"))
            .and_then(|_| ok(mbedtls_x509write_crt_set_subject_alternative_name(&mut w, &names), "address"))
            .and_then(|_| {
                let n = mbedtls_x509write_crt_der(&mut w, to.as_mut_ptr(), to.len(), Some(random), null_mut());
                ok(n.min(0), "signature").map(|_| n as usize)
            });
        mbedtls_x509write_crt_free(&mut w);
        made?
    };
    // It is written from the end.
    Ok(to.split_off(to.len() - n))
}

/// One connection.
struct Talk {
    ssl: mbedtls_ssl_context,
    /// Belongs to the `Link`, which lets go of this first.
    fd: RawFd,
    broken: bool,
    /// The library keeps pointers into it.
    _server: Arc<Server>,
}
/// What the library reads from and writes to, during one call.
struct Wire {
    s: ManuallyDrop<TcpStream>,
    until: Instant,
}
fn later(e: &Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
}
unsafe extern "C" fn send(to: *mut c_void, b: *const c_uchar, n: usize) -> c_int {
    // SAFETY: `to` is the `Wire` of `Talk::call`, and `b` has `n` bytes.
    let (w, b) = unsafe { (&mut *to.cast::<Wire>(), std::slice::from_raw_parts(b, n)) };
    match w.s.write(b) {
        Ok(n) => n as _,
        Err(e) if later(&e) => MBEDTLS_ERR_SSL_WANT_WRITE,
        Err(_) => MBEDTLS_ERR_SSL_CONN_EOF,
    }
}
unsafe extern "C" fn receive(from: *mut c_void, b: *mut c_uchar, n: usize) -> c_int {
    // SAFETY: `from` is the `Wire` of `Talk::call`, and `b` has room for `n` bytes.
    let (w, b) = unsafe { (&mut *from.cast::<Wire>(), std::slice::from_raw_parts_mut(b, n)) };
    if Instant::now() > w.until {
        return MBEDTLS_ERR_SSL_TIMEOUT;
    }
    match w.s.read(b) {
        Ok(n) => n as _,
        Err(e) if later(&e) => MBEDTLS_ERR_SSL_WANT_READ,
        Err(_) => MBEDTLS_ERR_SSL_CONN_EOF,
    }
}

impl Talk {
    fn agree(server: &Arc<Server>, s: &TcpStream, stop: &AtomicBool) -> Result<Box<Self>> {
        // SAFETY: a C structure without references, initialized at once.
        let mut t = Box::new(Talk { ssl: unsafe { std::mem::zeroed() }, fd: s.as_raw_fd(), broken: false, _server: server.clone() });
        // SAFETY: the configuration is complete, nobody changes it any more, and it lives as long as `t`.
        unsafe {
            mbedtls_ssl_init(&mut t.ssl);
            ok(mbedtls_ssl_setup(&mut t.ssl, &server.conf), "connection")?;
        }
        let until = Instant::now() + AGREE;
        loop {
            // SAFETY: `ssl` is set up.
            match t.call(until, |ssl| unsafe { mbedtls_ssl_handshake(ssl) }) {
                0 => return Ok(t),
                MBEDTLS_ERR_SSL_WANT_READ | MBEDTLS_ERR_SSL_WANT_WRITE if Instant::now() < until && !stop.load(Relaxed) => {}
                r => {
                    t.broken = true;
                    ok(r, "agreement")?;
                }
            }
        }
    }
    fn call(&mut self, until: Instant, f: impl FnOnce(*mut mbedtls_ssl_context) -> c_int) -> c_int {
        // SAFETY: the socket is open for as long as this exists, and is not closed here.
        let mut w = Wire { s: ManuallyDrop::new(unsafe { TcpStream::from_raw_fd(self.fd) }), until };
        // SAFETY: the pointer to `w` is taken away again before `w` is gone.
        unsafe { mbedtls_ssl_set_bio(&mut self.ssl, (&raw mut w).cast(), Some(send), Some(receive), None) };
        let r = f(&mut self.ssl);
        // SAFETY: as above.
        unsafe { mbedtls_ssl_set_bio(&mut self.ssl, null_mut(), None, None, None) };
        r
    }
    fn result(&mut self, r: c_int) -> Result<usize> {
        match r {
            0.. => Ok(r as _),
            MBEDTLS_ERR_SSL_PEER_CLOSE_NOTIFY | MBEDTLS_ERR_SSL_CONN_EOF => Ok(0),
            MBEDTLS_ERR_SSL_WANT_READ => Err(ErrorKind::WouldBlock.into()),
            _ => {
                self.broken = true;
                Err(Error::other(format!("connection: -{:#x}", -r)))
            }
        }
    }
}
impl Cipher for Talk {
    fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        // SAFETY: `b` has this much room.
        let r = self.call(Instant::now() + PIECE, |ssl| unsafe { mbedtls_ssl_read(ssl, b.as_mut_ptr(), b.len()) });
        self.result(r)
    }
    fn write(&mut self, b: &[u8]) -> Result<usize> {
        // SAFETY: `b` has this many bytes.
        let r = self.call(Instant::now() + PIECE, |ssl| unsafe { mbedtls_ssl_write(ssl, b.as_ptr(), b.len()) });
        self.result(r)
    }
    fn waiting(&self) -> bool {
        // SAFETY: `ssl` is set up.
        unsafe { mbedtls_ssl_check_pending(&self.ssl) != 0 }
    }
    fn close(&mut self) {
        if !self.broken {
            // SAFETY: `ssl` is set up.
            self.call(Instant::now(), |ssl| unsafe { mbedtls_ssl_close_notify(ssl) });
        }
    }
}
impl Drop for Talk {
    fn drop(&mut self) {
        // SAFETY: initialized in `agree`.
        unsafe { mbedtls_ssl_free(&mut self.ssl) };
    }
}
