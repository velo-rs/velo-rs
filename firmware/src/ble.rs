//! Bluetooth, and the sensors that use it. This side finds and connects them and passes on what they say; what it means, and
//! which ones are the rider's, is decided in `velo_core::sensors`. The rider's iPhone has its own file, `phone`.
//!
//! The stack calls back on its own thread. Those calls only put a note into a channel, and one thread here reads
//! the notes and decides everything, so nothing has to be locked. It is off while Wi-Fi is on. Sensors are never paired,
//! and the stack keeps nothing in flash.
use crate::phone::{Phone, Said};
use crate::tiles::clock;
use crate::Event;
use esp_idf_svc::sys::*;
use std::collections::VecDeque;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use library::post::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Mutex;
use std::time::Duration;
use velo_core::music::Key;
use velo_core::phone::Task;
use velo_core::sensors::{advert, Address, SensorEvent, Wanted, BATTERY_DATA, CYCLE_DATA, HEART_DATA, MAX_LINKS, POWER_DATA};

/// The switch of the messages of a measurement.
pub const SWITCH: u16 = 0x2902;
const LAST: u16 = 0xffff;
/// Advertisements that may wait to be read. In a crowded place there are hundreds a second.
const MOST_ADVERTS: u32 = 24;

pub enum Note {
    Want(Task),
    /// About the iPhone; and what the rider says to its number.
    Phone(Said),
    Answer(bool),
    /// A call is answered, or declined; and a key for the music.
    Call(u32, bool),
    Key(Key),
    Stop(SyncSender<()>),
    /// The stack is up, or has started anew and forgotten everything.
    Ready,
    Restarted(c_int),
    Advert(Address, u8, i8, Vec<u8>),
    ScanOver,
    /// The end of an attempt to connect, and the number of the connection.
    Connected(c_int, u16),
    /// The end of a connection, with whom, and why.
    Gone(u16, Address, c_int),
    /// A measurement: the handles of its description and its value, what may be done with it, and what it is.
    Has(u16, [u16; 2], u8, u16),
    /// Something that belongs to a measurement.
    Extra(u16, u16, u16),
    Value(u16, Vec<u8>),
    /// The last question about this connection has been answered: 0 if well.
    Done(u16, c_int),
    Data(u16, u16, Vec<u8>),
}

static NOTES: Mutex<Option<Sender<Note>>> = Mutex::new(None);
static ADVERTS: AtomicU32 = AtomicU32::new(0);

pub fn note(n: Note) {
    if let Some(tx) = NOTES.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(n);
    }
}

/// Asks something over a connection while the stack's own thread has to wait. It notes a question only after sending it: an
/// answer that is quicker than that is lost, and with it everything that would follow, for half a minute. That happens when
/// the asking thread is held up in between. Both run on the same core, so the one with the higher priority is not.
pub fn undisturbed<T>(ask: impl FnOnce() -> T) -> T {
    /// The stack's thread has 21.
    const ABOVE: u32 = 22;
    // SAFETY: about this thread only, and it gets back what it had.
    unsafe {
        let usual = uxTaskPriorityGet(std::ptr::null_mut());
        vTaskPrioritySet(std::ptr::null_mut(), ABOVE);
        let r = ask();
        vTaskPrioritySet(std::ptr::null_mut(), usual);
        r
    }
}

extern "C" fn host(_: *mut c_void) {
    // SAFETY: the usual body of this thread. The first call returns when the stack is stopped, the second ends
    // the thread.
    unsafe {
        nimble_port_run();
        nimble_port_freertos_deinit();
    }
}
extern "C" fn ready() {
    note(Note::Ready);
}
extern "C" fn restarted(why: c_int) {
    note(Note::Restarted(why));
}

/// # Safety
/// `om` is a message of the stack, which stays valid during the call.
pub unsafe fn copy(mut om: *const os_mbuf, most: usize) -> Vec<u8> {
    let mut v = Vec::new();
    while !om.is_null() && v.len() < most {
        let part = &*om;
        if !part.om_data.is_null() {
            v.extend_from_slice(std::slice::from_raw_parts(part.om_data, part.om_len as usize));
        }
        om = part.om_next.sle_next;
    }
    v
}

extern "C" fn on_gap(e: *mut ble_gap_event, _: *mut c_void) -> c_int {
    // SAFETY: the stack passes a valid event, and `type_` says which part of the union is filled in.
    unsafe {
        let e = &*e;
        let u = &e.__bindgen_anon_1;
        match e.type_ as u32 {
            BLE_GAP_EVENT_DISC => {
                let d = &u.disc;
                if ADVERTS.load(Relaxed) < MOST_ADVERTS && !d.data.is_null() {
                    ADVERTS.fetch_add(1, Relaxed);
                    note(Note::Advert(d.addr.val, d.addr.type_, d.rssi, std::slice::from_raw_parts(d.data, d.length_data as usize).to_vec()));
                }
            }
            BLE_GAP_EVENT_DISC_COMPLETE => note(Note::ScanOver),
            BLE_GAP_EVENT_CONNECT => note(Note::Connected(u.connect.status, u.connect.conn_handle)),
            BLE_GAP_EVENT_DISCONNECT => note(Note::Gone(u.disconnect.conn.conn_handle, u.disconnect.conn.peer_id_addr.val, u.disconnect.reason)),
            BLE_GAP_EVENT_NOTIFY_RX => note(Note::Data(u.notify_rx.conn_handle, u.notify_rx.attr_handle, copy(u.notify_rx.om, 64))),
            _ => {}
        }
    }
    0
}

/// The number of a service or measurement, if it is one of the short, public ones.
pub fn short(u: &ble_uuid_any_t) -> u16 {
    // SAFETY: every kind begins with the same field, which says what kind it is.
    unsafe { if u.u.type_ as u32 == BLE_UUID_TYPE_16 { u.u16_.value } else { 0 } }
}
pub fn well(e: *const ble_gatt_error) -> bool {
    outcome(e) == 0
}
pub fn outcome(e: *const ble_gatt_error) -> c_int {
    // SAFETY: valid during the call. "Done" only means that there is no more.
    unsafe { e.as_ref() }.map_or(-1, |e| if e.status as u32 == BLE_HS_EDONE { 0 } else { e.status as c_int })
}
extern "C" fn on_has(conn: u16, e: *const ble_gatt_error, c: *const ble_gatt_chr, _: *mut c_void) -> c_int {
    // SAFETY: valid during the call if there is one.
    match unsafe { c.as_ref() } {
        Some(c) if well(e) => note(Note::Has(conn, [c.def_handle, c.val_handle], c.properties, short(&c.uuid))),
        _ => note(Note::Done(conn, outcome(e))),
    }
    0
}
extern "C" fn on_extra(conn: u16, e: *const ble_gatt_error, _: u16, d: *const ble_gatt_dsc, _: *mut c_void) -> c_int {
    // SAFETY: as above.
    match unsafe { d.as_ref() } {
        Some(d) if well(e) => note(Note::Extra(conn, d.handle, short(&d.uuid))),
        _ => note(Note::Done(conn, outcome(e))),
    }
    0
}
extern "C" fn on_value(conn: u16, e: *const ble_gatt_error, a: *mut ble_gatt_attr, _: *mut c_void) -> c_int {
    // SAFETY: as above; the message belongs to the stack, which frees it.
    if let Some(a) = unsafe { a.as_ref() }.filter(|_| well(e)) {
        note(Note::Value(conn, unsafe { copy(a.om, 64) }));
    }
    note(Note::Done(conn, outcome(e)));
    0
}
extern "C" fn on_written(conn: u16, e: *const ble_gatt_error, _: *mut ble_gatt_attr, _: *mut c_void) -> c_int {
    note(Note::Done(conn, outcome(e)));
    0
}

/// What to ask a sensor, one after the other.
#[derive(Clone, Copy, Debug)]
enum Question {
    Everything,
    /// Where the switch of the measurement is: between these two.
    Switch(u16, u16),
    On(u16),
    Read(u16),
}

struct Link {
    conn: u16,
    addr: Address,
    /// All it has: the handles, what may be done, and the number.
    has: Vec<([u16; 2], u8, u16)>,
    asked: Option<Question>,
    todo: VecDeque<Question>,
    switch: Option<u16>,
    since: i64,
    /// When the question was asked, and how many measurements have come.
    asked_at: i64,
    came: u32,
}

struct Driver {
    events: Sender<Event>,
    want: Wanted,
    ready: bool,
    own: u8,
    links: Vec<Link>,
    /// Who is being connected, and since when.
    trying: Option<(Address, i64)>,
    /// Until then it listens closely: a sensor of the rider has just been added or lost.
    keen: i64,
    /// How the search was started: for new ones, too?
    scanning: Option<bool>,
    /// Not before this, after it was refused.
    listen_from: i64,
    /// Who has disappointed, and until when to leave it alone.
    later: Vec<(Address, i64)>,
    /// Who does not answer about the battery.
    silent: Vec<Address>,
    phone: Phone,
}

/// A sensor speaks once to four times a second, and each meeting keeps both radios awake: once it has answered everything, eight
/// to ten of them a second are enough. One that has asked for fewer keeps what it has.
fn calm(conn: u16) {
    // SAFETY: the stack fills in the one, for which zeros are fine, and copies the other.
    let r = undisturbed(|| unsafe {
        let mut is: ble_gap_conn_desc = std::mem::zeroed();
        if ble_gap_conn_find(conn, &mut is) != 0 || is.conn_itvl >= 80 {
            return 0;
        }
        // In steps of 1.25 and 10 ms.
        let p = ble_gap_upd_params { itvl_min: 80, itvl_max: 100, latency: is.conn_latency, supervision_timeout: is.supervision_timeout.max(600), min_ce_len: 0, max_ce_len: 0 };
        ble_gap_update_params(conn, &p)
    });
    if r != 0 {
        log!("bluetooth: a sensor stays at its pace ({r})");
    }
}

impl Driver {
    fn tell(&self, e: SensorEvent) {
        let _ = self.events.send(Event::Sensor(e));
    }
    fn wants(&self, a: &Address) -> bool {
        self.want.connect.iter().any(|(b, _)| a == b)
    }
    fn missing(&self) -> bool {
        self.links.len() < MAX_LINKS && self.want.connect.iter().any(|(a, _)| !self.links.iter().any(|l| l.addr == *a))
    }
    fn avoid(&mut self, a: Address, seconds: i64) {
        self.later.retain(|l| l.0 != a);
        self.later.push((a, clock() + seconds * 1_000_000));
    }

    /// The list of whom to listen for has changed, or the radio remembers who has been heard already.
    fn listen_anew(&mut self) {
        self.keen = clock() + 60_000_000;
        if self.scanning.take().is_some() {
            // SAFETY: the stack is up.
            unsafe { ble_gap_disc_cancel() };
        }
    }

    /// Listens if there is a reason to: all the time for new sensors, half of it for those of the rider, and
    /// a tenth of it once they have not come for a minute.
    fn listen(&mut self) {
        if let Some((a, _)) = self.trying.filter(|t| clock() - t.1 > 40_000_000) {
            // Longer than all its attempts together. Whatever has happened: no sensor must be waited for forever.
            log!("bluetooth: no answer to an attempt to connect");
            // SAFETY: the stack is up.
            unsafe { ble_gap_conn_cancel() };
            self.trying = None;
            self.avoid(a, 1);
        }
        let want = (self.want.search || self.missing()).then_some(self.want.search);
        if !self.ready || self.trying.is_some() || self.scanning == want || clock() < self.listen_from {
            return;
        }
        if self.scanning.take().is_some() {
            // SAFETY: the stack is up.
            unsafe { ble_gap_disc_cancel() };
        }
        let Some(all) = want else { return };
        // In steps of 0.625 ms: how often, and how long each time.
        let window = if all { 120 } else if clock() < self.keen { 400 } else { 80 };
        let mut p = ble_gap_disc_params { itvl: if all { 160 } else { 800 }, window, ..Default::default() };
        // Names often come only when asked for.
        p.set_passive(!all as u8);
        // Each one once; the search starts anew every few seconds, so nobody is missed for long.
        p.set_filter_duplicates(1);
        if !all {
            // Only those of the rider, however many others there are, and each time they call: then an attempt
            // that failed is made again at once.
            let mine: Vec<ble_addr_t> = self.want.connect.iter().map(|(a, k)| ble_addr_t { type_: *k, val: *a }).collect();
            // SAFETY: the stack copies the list; it is neither listening nor connecting now.
            let r = unsafe { ble_gap_wl_set(mine.as_ptr(), mine.len() as u8) };
            if r == 0 {
                p.filter_policy = BLE_HCI_SCAN_FILT_USE_WL as u8;
                p.set_filter_duplicates(0);
            } else {
                log!("bluetooth: listens to everybody ({r})");
            }
        }
        // SAFETY: the stack copies the parameters; the callback is a plain function.
        let r = unsafe { ble_gap_disc(self.own, if all { 5_000 } else { 15_000 }, &p, Some(on_gap), std::ptr::null_mut()) };
        if r == 0 {
            self.scanning = want;
        } else {
            self.listen_from = clock() + 3_000_000;
            log!("bluetooth: cannot listen ({r})");
        }
    }

    fn connect(&mut self, a: Address, kind: u8) {
        if self.scanning.take().is_some() {
            // SAFETY: the stack is up. It cannot listen and connect at the same time.
            unsafe { ble_gap_disc_cancel() };
        }
        // Up to fifty milliseconds between two messages, and gone after five seconds of silence.
        let p = ble_gap_conn_params { scan_itvl: 96, scan_window: 96, itvl_min: 24, itvl_max: 40, latency: 0, supervision_timeout: 500, min_ce_len: 0, max_ce_len: 0 };
        let peer = ble_addr_t { type_: kind, val: a };
        // SAFETY: the stack copies both.
        let r = unsafe { ble_gap_connect(self.own, &peer, 6_000, &p, Some(on_gap), std::ptr::null_mut()) };
        if r == 0 {
            self.trying = Some((a, clock()));
        } else {
            log!("bluetooth: cannot connect ({r})");
            self.avoid(a, 5);
        }
    }
    fn end(&self, conn: u16) {
        // SAFETY: a number the stack gave us; at worst it knows it no more. 0x13: ended by the user.
        unsafe { ble_gap_terminate(conn, 0x13) };
    }

    /// Asks the next question.
    fn ask(&mut self, i: usize) {
        let l = &mut self.links[i];
        l.asked = l.todo.pop_front();
        l.asked_at = clock();
        if l.asked.is_none() {
            log!("bluetooth: a sensor has answered everything after {} ms", (l.asked_at - l.since) / 1000);
            calm(l.conn);
        }
        let (conn, null) = (l.conn, std::ptr::null_mut());
        // SAFETY: the stack copies what is written; the callbacks are plain functions.
        let r = undisturbed(|| unsafe {
            match l.asked {
                None => 0,
                Some(Question::Everything) => ble_gattc_disc_all_chrs(conn, 1, LAST, Some(on_has), null),
                Some(Question::Switch(a, b)) => ble_gattc_disc_all_dscs(conn, a, b, Some(on_extra), null),
                Some(Question::On(h)) => ble_gattc_write_flat(conn, h, [1u8, 0].as_ptr().cast(), 2, Some(on_written), null),
                Some(Question::Read(h)) => ble_gattc_read(conn, h, Some(on_value), null),
            }
        });
        if r != 0 {
            log!("bluetooth: question {:?} fails ({r})", l.asked);
            self.end(conn);
        }
    }

    /// A question has been answered: draws the conclusions and asks the next one.
    fn answered(&mut self, i: usize, status: c_int) {
        let well = status == 0;
        let l = &mut self.links[i];
        let silent = self.silent.contains(&l.addr);
        match l.asked {
            Some(Question::Everything) => {
                for (k, (h, may, what)) in l.has.iter().enumerate() {
                    // Everything up to the next one belongs to it.
                    let end = l.has.get(k + 1).map_or(LAST, |n| n.0[0].saturating_sub(1));
                    if [HEART_DATA, CYCLE_DATA, POWER_DATA, BATTERY_DATA].contains(what) {
                        if *what == BATTERY_DATA && silent {
                            continue;
                        }
                        if *what == BATTERY_DATA {
                            l.todo.push_back(Question::Read(h[1]));
                        }
                        // It can send messages by itself, and there is room for the switch.
                        if may & 0x10 != 0 && end > h[1] {
                            l.todo.push_front(Question::Switch(h[1], end));
                        }
                    }
                }
                if l.todo.is_empty() {
                    log!("bluetooth: a sensor has nothing to say ({status})");
                    let (a, conn) = (l.addr, l.conn);
                    self.avoid(a, if well { 120 } else { 5 });
                    return self.end(conn);
                }
            }
            Some(Question::Switch(..)) => {
                if let Some(h) = l.switch.take() {
                    l.todo.push_front(Question::On(h));
                }
            }
            Some(Question::On(_)) if !well => log!("bluetooth: a sensor refuses to send ({status})"),
            _ => {}
        }
        self.ask(i);
    }

    fn take(&mut self, n: Note) {
        let link = |c: u16| self.links.iter().position(|l| l.conn == c);
        match n {
            Note::Ready => {
                let mut own = 0;
                // SAFETY: writes one byte. The chip has an address of its own, which is type 0.
                unsafe { ble_hs_id_infer_auto(0, &mut own) };
                // When it starts anew, something may have been begun just before. The stack believes that this goes on, and
                // would refuse to begin it ever again.
                // SAFETY: the stack is up.
                unsafe {
                    ble_gap_adv_stop();
                    ble_gap_disc_cancel();
                    ble_gap_conn_cancel();
                }
                // Sensors do not care who asks, but others listen: for them the unit is somebody else at every start.
                let public = own;
                // SAFETY: the stack is up, nothing is going on yet, and it copies the address.
                unsafe {
                    let mut a = ble_addr_t::default();
                    if ble_hs_id_gen_rnd(0, &mut a) == 0 && ble_hs_id_set_rnd(a.val.as_ptr()) == 0 {
                        own = BLE_OWN_ADDR_RANDOM as u8;
                    } else {
                        log!("bluetooth: no other address for the sensors");
                    }
                }
                self.links.iter().for_each(|l| self.tell(SensorEvent::Down(l.addr)));
                self.links.clear();
                (self.ready, self.own, self.trying, self.scanning) = (true, own, None, None);
                self.keen = clock() + 60_000_000;
                log!("bluetooth: on");
                self.tell(SensorEvent::Ready);
                self.phone.ready(public);
            }
            Note::Restarted(why) => {
                self.ready = false;
                self.phone.restarted();
                log!("bluetooth: the radio starts anew ({why})");
            }
            Note::Phone(s) => self.phone.take(s),
            Note::Answer(same) => self.phone.answer(same),
            Note::Call(uid, answer) => self.phone.act(uid, answer),
            Note::Key(k) => self.phone.key(k),
            Note::Want(Task { sensors: w, phone }) => {
                self.phone.want(phone);
                if w != self.want {
                    self.listen_anew();
                }
                self.want = w;
                for l in self.links.iter().filter(|l| !self.wants(&l.addr)) {
                    self.end(l.conn);
                }
                if self.trying.is_some_and(|t| !self.wants(&t.0)) {
                    // SAFETY: the stack is up; it answers with a failed attempt.
                    unsafe { ble_gap_conn_cancel() };
                }
            }
            Note::Advert(addr, kind, rssi, d) => {
                ADVERTS.fetch_sub(1, Relaxed);
                let (gives, name) = advert(&d);
                if self.want.search && (gives != 0 || !name.is_empty()) {
                    self.tell(SensorEvent::Found { addr, kind, gives, name, rssi });
                }
                let now = clock();
                self.later.retain(|l| l.1 > now);
                let free = self.trying.is_none() && self.links.len() < MAX_LINKS && !self.links.iter().any(|l| l.addr == addr);
                if free && self.wants(&addr) && !self.later.iter().any(|l| l.0 == addr) {
                    self.connect(addr, kind);
                }
            }
            Note::ScanOver => self.scanning = None,
            Note::Connected(status, conn) => {
                let Some((addr, _)) = self.trying.take() else { return if status == 0 { self.end(conn) } };
                if status != 0 {
                    log!("bluetooth: a sensor does not answer ({status})");
                    return self.avoid(addr, 1);
                }
                self.links.push(Link { conn, addr, has: vec![], asked: None, todo: [Question::Everything].into(), switch: None, since: clock(), asked_at: 0, came: 0 });
                if !self.wants(&addr) {
                    return self.end(conn);
                }
                log!("bluetooth: a sensor is connected, {} now", self.links.len());
                self.tell(SensorEvent::Up(addr));
                self.ask(self.links.len() - 1);
            }
            Note::Gone(conn, addr, why) => {
                let Some(i) = link(conn) else {
                    // Broken off before it was a connection. Then the stack says nothing else about it.
                    if self.trying.is_some_and(|t| t.0 == addr) {
                        log!("bluetooth: the connection did not come about ({why})");
                        self.trying = None;
                        self.avoid(addr, 1);
                    }
                    return;
                };
                let l = self.links.remove(i);
                let open = l.asked.map_or("nothing".into(), |q| format!("{q:?} for {} s", (clock() - l.asked_at) / 1_000_000));
                log!("bluetooth: a sensor is gone after {} s ({why}); {} messages came, unanswered: {open}", (clock() - l.since) / 1_000_000, l.came);
                // It never answers about its battery: next time that is not asked, or the connection ends again.
                if matches!(l.asked, Some(Question::Read(_))) && clock() - l.asked_at > 20_000_000 && !self.silent.contains(&l.addr) {
                    self.silent.push(l.addr);
                }
                self.keen = clock() + 60_000_000;
                self.tell(SensorEvent::Down(l.addr));
                // One that comes and goes at once should not keep the radio busy.
                if clock() - l.since < 3_000_000 && !self.later.iter().any(|x| x.0 == l.addr) {
                    self.avoid(l.addr, 2);
                }
            }
            Note::Has(conn, h, may, what) => {
                if let Some(i) = link(conn).filter(|i| self.links[*i].has.len() < 100) {
                    self.links[i].has.push((h, may, what));
                }
            }
            Note::Extra(conn, h, what) => {
                if let Some(i) = link(conn).filter(|_| what == SWITCH) {
                    self.links[i].switch = self.links[i].switch.or(Some(h));
                }
            }
            Note::Value(conn, d) => {
                if let Some(i) = link(conn) {
                    self.tell(SensorEvent::Data(self.links[i].addr, BATTERY_DATA, d));
                }
            }
            Note::Done(conn, status) => {
                if let Some(i) = link(conn) {
                    self.answered(i, status);
                }
            }
            Note::Data(conn, h, d) => {
                if let Some(i) = link(conn) {
                    self.links[i].came += 1;
                    let l = &self.links[i];
                    if l.came == 1 {
                        log!("bluetooth: the first measurement after {} ms", (clock() - l.since) / 1000);
                    }
                    if let Some(x) = l.has.iter().find(|x| x.0[1] == h) {
                        self.tell(SensorEvent::Data(l.addr, x.2, d));
                    }
                }
            }
            Note::Stop(_) => {}
        }
    }
}

fn run(rx: Receiver<Note>, events: Sender<Event>) {
    let phone = Phone::new(events.clone());
    let mut d = Driver { phone, events, want: Wanted::default(), ready: false, own: 0, links: vec![], trying: None, keen: 0, scanning: None, listen_from: 0, later: vec![], silent: vec![] };
    crate::clocks::bluetooth(true);
    // SAFETY: starts the radio and the stack; both are off, see `Bluetooth::set`.
    let r = unsafe { nimble_port_init() };
    let up = r == 0;
    if up {
        // SAFETY: the stack reads these only on its thread, which starts with the last line.
        unsafe {
            ble_hs_cfg.sync_cb = Some(ready);
            ble_hs_cfg.reset_cb = Some(restarted);
            // The two services every device has, for the questions of the sensors.
            ble_svc_gap_init();
            ble_svc_gatt_init();
            crate::phone::prepare();
            nimble_port_freertos_init(Some(host));
        }
    } else {
        log!("bluetooth: does not start ({r})");
        d.tell(SensorEvent::Failed);
    }
    let start = clock();
    let mut patient = true;
    loop {
        crate::tell_stack("sensors");
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Note::Stop(done)) => {
                if up {
                    // SAFETY: ends all connections and the other thread, then switches the radio off.
                    let r = unsafe {
                        let r = nimble_port_stop();
                        if r == 0 { nimble_port_deinit() } else { r }
                    };
                    log!("bluetooth: {}", if r == 0 { "off".into() } else { format!("does not stop ({r})") });
                }
                let _ = done.try_send(());
                return;
            }
            Ok(n) => d.take(n),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        d.listen();
        d.phone.step();
        if up && !d.ready && patient && clock() - start > 5_000_000 {
            patient = false;
            log!("bluetooth: the radio does not answer");
            d.tell(SensorEvent::Failed);
        }
    }
}

pub struct Bluetooth {
    events: Sender<Event>,
    on: Option<Sender<Note>>,
}

impl Bluetooth {
    pub fn new(events: Sender<Event>) -> Self {
        Self { events, on: None }
    }
    /// What it should be doing from now on.
    pub fn set(&mut self, w: Task) {
        if !w.on() {
            return self.off();
        }
        if self.on.is_none() {
            log!("bluetooth: starts, {} KB free", crate::net::fast_memory() >> 10);
            let (tx, rx) = channel();
            *NOTES.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
            ADVERTS.store(0, Relaxed);
            let events = self.events.clone();
            const STACK: usize = 8 << 10;
            let _set = crate::journal::thread_outside(c"sensors", STACK, 5, Some(esp_idf_svc::hal::cpu::Core::Core0));
            if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(move || run(rx, events)) {
                log!("bluetooth: {e}");
                let _ = self.events.send(Event::Sensor(SensorEvent::Failed));
                return;
            }
            self.on = Some(tx);
        }
        if let Some(tx) = &self.on {
            let _ = tx.send(Note::Want(w));
        }
    }
    /// Whether both screens show the same number.
    pub fn answer(same: bool) {
        note(Note::Answer(same));
    }
    /// Answers a call on the iPhone, or declines it.
    pub fn call(uid: u32, answer: bool) {
        note(Note::Call(uid, answer));
    }
    /// A key for the music on the iPhone.
    pub fn key(k: Key) {
        note(Note::Key(k));
    }
    /// For whoever asks how full the unit is.
    pub fn battery(percent: u8) {
        crate::phone::BATTERY.store(percent, Relaxed);
    }
    /// Returns when the radio and its memory are free.
    pub fn off(&mut self) {
        let Some(tx) = self.on.take() else { return };
        let (done, over) = sync_channel(1);
        let _ = tx.send(Note::Stop(done));
        if over.recv_timeout(Duration::from_secs(8)).is_ok() {
            crate::clocks::bluetooth(false);
        }
        *NOTES.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let _ = self.events.send(Event::SensorsOff);
    }
}
