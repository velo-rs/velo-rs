//! For the rehearsal of Bluetooth in the emulator only (`tools/test_bluetooth.py`): the stack is the real one, but its radio
//! is a program on the computer, which plays the iPhone as well. What both say goes over the network, packed as over a
//! serial line: a byte that says what it is, and then the message.
use esp_idf_svc::sys::*;
use std::ffi::{c_int, c_void};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use library::post::{sync_channel, Sender};
use velo_core::ancs::News;
use velo_core::phone::PhoneEvent;

/// What the unit hears of the iPhone, said aloud. Only here: whoever speaks is made up.
pub fn aloud(e: &PhoneEvent) {
    match e {
        PhoneEvent::News(News::Ring { who, acts, .. }) => println!("heard: Ring|{who}|{acts}"),
        PhoneEvent::News(News::Missed { who, .. }) => println!("heard: Missed|{who}"),
        PhoneEvent::News(News::Message { from, text, quiet, .. }) => println!("heard: Message|{from}|{text}|{quiet}"),
        PhoneEvent::News(News::Gone(_)) => println!("heard: Gone"),
        PhoneEvent::News(News::App { name, .. }) => println!("heard: App|{name}"),
        PhoneEvent::News(News::Acted { answer, well }) => println!("heard: Acted|{answer}|{well}"),
        PhoneEvent::Music(Some(m)) => println!("heard: Music|{}|{}|{}|{:?}|{:?}", m.title, m.artist, m.playing, m.volume, m.keys),
        e => println!("heard: {e:?}"),
    }
}

/// The computer, as the emulated network shows it.
const RADIO: &str = "10.0.2.2:7200";
const COMMAND: u8 = 1;
const DATA: u8 = 2;
const EVENT: u8 = 4;

static LINE: Mutex<Option<Arc<TcpStream>>> = Mutex::new(None);

fn send(kind: u8, d: &[u8]) -> c_int {
    let l = LINE.lock().unwrap_or_else(|e| e.into_inner());
    let all = [&[kind], d].concat();
    match l.as_ref().map(|s| (&**s).write_all(&all)) {
        Some(Ok(())) => 0,
        _ => -1,
    }
}

/// Keep command replies moving while the host is still working through a burst of data.
fn listen(s: &TcpStream) -> io::Result<()> {
    let active = AtomicBool::new(true);
    let (to_host, from_radio) = sync_channel::<Vec<u8>>(64);
    std::thread::scope(|scope| {
        std::thread::Builder::new().stack_size(8 << 10).spawn_scoped(scope, || {
            while let Ok(packet) = from_radio.recv() {
                if let Err(e) = give_acl(&packet, &active) {
                    log!("radio: {e}");
                    let _ = s.shutdown(Shutdown::Both);
                    break;
                }
            }
        })?;
        let result = read_packets(s, &to_host);
        active.store(false, Relaxed);
        drop(to_host);
        result
    })
}

/// The emulated network loses a packet now and then, and sends it again after more than a second. Until then the host may wait
/// for the answer to a command, and takes nothing else.
const PATIENCE_MS: u64 = 4_000;

fn give_acl(packet: &[u8], active: &AtomicBool) -> io::Result<()> {
    for _ in 0..PATIENCE_MS / 5 {
        if !active.load(Relaxed) { return Ok(()); }
        // SAFETY: the stack allocates the buffer. A successful handoff transfers ownership to it.
        unsafe {
            let om = ble_transport_alloc_acl_from_ll();
            if !om.is_null() {
                if os_mbuf_append(om, packet.as_ptr().cast(), packet.len() as u16) != 0 {
                    os_mbuf_free_chain(om);
                    return Err(io::Error::other("the Bluetooth receive buffer could not hold a packet"));
                }
                ble_transport_to_hs_acl_impl(om);
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Err(io::Error::other("the Bluetooth receive pool did not drain"))
}

fn read_packets(mut s: &TcpStream, to_host: &Sender<Vec<u8>>) -> io::Result<()> {
    loop {
        let mut kind = [0];
        s.read_exact(&mut kind)?;
        let data = kind[0] == DATA;
        let mut m = vec![0; if data { 4 } else { 2 }];
        s.read_exact(&mut m)?;
        let more = if data { u16::from_le_bytes([m[2], m[3]]) as usize } else { m[1] as usize };
        let head = m.len();
        m.resize(head + more, 0);
        s.read_exact(&mut m[head..])?;
        if data {
            to_host.try_send(m).map_err(|_| io::Error::other("the Bluetooth data queue is unavailable"))?;
        } else if kind[0] == EVENT {
            // SAFETY: the stack gives the buffers and takes them back. An event has at most 257 bytes, which is their size.
            unsafe {
                // Reports of others may be lost, everything else may not.
                let report = m[0] == 0x3e && m.get(2) == Some(&2);
                let mut b = ble_transport_alloc_evt(report as c_int);
                while b.is_null() && !report {
                    std::thread::sleep(Duration::from_millis(5));
                    b = ble_transport_alloc_evt(0);
                }
                if !b.is_null() {
                    std::ptr::copy_nonoverlapping(m.as_ptr(), b.cast(), m.len());
                    ble_transport_to_hs_evt_impl(b);
                }
            }
        }
    }
}

extern "C" {
    fn ble_transport_to_hs_evt_impl(buf: *mut c_void) -> c_int;
    fn ble_transport_to_hs_acl_impl(om: *mut os_mbuf) -> c_int;
}

/// The stack starts its radio.
#[no_mangle]
extern "C" fn ble_transport_ll_init() {
    match TcpStream::connect(RADIO) {
        Ok(s) => {
            let _ = s.set_nodelay(true);
            let s = Arc::new(s);
            *LINE.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.clone());
            let run = move || {
                if let Err(e) = listen(&s) {
                    log!("radio: {e}");
                }
            };
            if let Err(e) = std::thread::Builder::new().stack_size(8 << 10).spawn(run) {
                log!("radio: {e}");
            }
        }
        Err(e) => log!("radio: {e}"),
    }
}
#[no_mangle]
extern "C" fn ble_transport_ll_deinit() {
    if let Some(s) = LINE.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = s.shutdown(Shutdown::Both);
    }
}
/// # Safety
/// Called by the stack, with a command of its own.
#[no_mangle]
unsafe extern "C" fn ble_transport_to_ll_cmd_impl(b: *mut c_void) -> c_int {
    let p = b.cast::<u8>();
    let r = send(COMMAND, std::slice::from_raw_parts(p, 3 + *p.add(2) as usize));
    ble_transport_free(b);
    r
}
/// # Safety
/// Called by the stack, with a message of its own.
#[no_mangle]
unsafe extern "C" fn ble_transport_to_ll_acl_impl(om: *mut os_mbuf) -> c_int {
    let d = crate::ble::copy(om, 4096);
    os_mbuf_free_chain(om);
    send(DATA, &d)
}
