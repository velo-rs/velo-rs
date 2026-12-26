//! The radio's side of the rider's iPhone: lets itself be found, is paired with it, and asks it for its notifications. What
//! they mean and what is shown of them is decided in `velo_core::{ancs, phone}`. Like all of Bluetooth it is one thread that
//! reads notes (see `ble`).
//!
//! In its settings an iPhone lists only a few kinds of accessories. So the unit says that it is an input device; but what it
//! describes is no keyboard and no pointer, and it never sends anything. To read that, the iPhone has to be paired: it notices
//! and begins by itself. Nobody can be paired but while the rider wants it, and only with both numbers compared.
use crate::ble::{copy, note, outcome, undisturbed, well, Note};
use crate::tiles::clock;
use crate::{now_ms, Event};
use esp_idf_svc::sys::*;
use library::post::Sender;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut, without_provenance_mut};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;
use velo_core::ancs::{self, Ancs};
use velo_core::music::{self, Ams, Key, Write};
use velo_core::phone::{Bond, PhoneEvent, Want, Why};

extern "C" {
    /// Not in the headers the bindings are made from.
    fn ble_sm_inject_io(conn_handle: u16, pkey: *mut ble_sm_io) -> c_int;
    fn ble_hs_pvcy_set_our_irk(irk: *const u8) -> c_int;
}

/// What the stack says about the connection with the phone.
pub enum Said {
    /// It has come, or the attempt has failed.
    Came(c_int, u16),
    Gone(u16, c_int),
    /// Nobody can listen any more, or that has failed.
    Safe(u16, c_int),
    /// The one with this address wants to go on with a key that is not here.
    Unknown(ble_addr_t),
    /// What to do so that nobody is in between, and the number for it.
    Compare(u16, u8, u32),
    /// The unit does not call any more.
    Quiet,
    /// The notifications: where they are,
    Service(u16, [u16; 2]),
    /// what belongs to them: which part, and the handles of its description and its value,
    Part(u16, u8, [u16; 2]),
    /// and where the switch of the part is.
    Switch(u16, u16),
    /// The last question has been answered: 0 if well.
    Done(u16, c_int),
    /// The iPhone has taken, or refused, a question about a notification; or something about its music.
    Taken(u16, c_int),
    Played(u16),
    Data(u16, u16, Vec<u8>),
}
fn say(s: Said) {
    note(Note::Phone(s));
}

/// Somebody may be paired now.
static OPEN: AtomicBool = AtomicBool::new(false);
/// The connection that is safe. Nobody else is listened to.
static SAFE: AtomicU16 = AtomicU16::new(NOBODY);
const NOBODY: u16 = 0xffff;
/// How full the battery is. The iPhone shows it beside its own.
pub static BATTERY: AtomicU8 = AtomicU8::new(100);

// ---- what the unit says it is ----

const fn id(value: u16) -> ble_uuid16_t {
    ble_uuid16_t { u: ble_uuid_t { type_: BLE_UUID_TYPE_16 as u8 }, value }
}
static INFORMATION: ble_uuid16_t = id(0x180a);
static MAKER: ble_uuid16_t = id(0x2a29);
static MODEL: ble_uuid16_t = id(0x2a24);
static VERSION: ble_uuid16_t = id(0x2a26);
static PRODUCT: ble_uuid16_t = id(0x2a50);
static POWER: ble_uuid16_t = id(0x180f);
static LEVEL: ble_uuid16_t = id(0x2a19);
static INPUT: ble_uuid16_t = id(0x1812);
static INPUT_INFORMATION: ble_uuid16_t = id(0x2a4a);
static INPUT_MAP: ble_uuid16_t = id(0x2a4b);
static INPUT_CONTROL: ble_uuid16_t = id(0x2a4c);
static INPUT_REPORT: ble_uuid16_t = id(0x2a4d);
static INPUT_WHICH: ble_uuid16_t = id(0x2908);

/// What can be read, by the number that comes with the question.
const TEXTS: [&[u8]; 8] = [
    b"velo-rs",
    b"velo-rs",
    env!("CARGO_PKG_VERSION").as_bytes(),
    // The maker of the radio, by the list of the Bluetooth SIG; product and version 1.
    &[1, 0xe5, 0x02, 1, 0, 1, 0],
    // Version 1.11, no country, "is there to be connected".
    &[0x11, 0x01, 0, 2],
    // One byte of a kind that only its maker knows: page 0xff00, use 1, a collection with report 1 and use 2 in it.
    &[0x06, 0x00, 0xff, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x01, 0x09, 0x02, 0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xc0],
    // That byte. It never changes.
    &[0],
    // It is report 1, and goes in.
    &[1, 1],
];
const LEVEL_NOW: usize = 100;

extern "C" fn on_read(_: u16, _: u16, c: *mut ble_gatt_access_ctxt, what: *mut c_void) -> c_int {
    // SAFETY: valid during the call. What is written to the unit is not looked at.
    unsafe {
        let c = &*c;
        if ![BLE_GATT_ACCESS_OP_READ_CHR, BLE_GATT_ACCESS_OP_READ_DSC].contains(&(c.op as u32)) {
            return 0;
        }
        let level = [BATTERY.load(Relaxed).min(100)];
        let d = if what.addr() == LEVEL_NOW { &level[..] } else { TEXTS.get(what.addr()).copied().unwrap_or(&[]) };
        if os_mbuf_append(c.om, d.as_ptr().cast(), d.len() as u16) == 0 { 0 } else { BLE_ATT_ERR_INSUFFICIENT_RES as c_int }
    }
}

const READ: u32 = BLE_GATT_CHR_F_READ;
/// Only for somebody who is paired.
const READ_SAFE: u32 = BLE_GATT_CHR_F_READ | BLE_GATT_CHR_F_READ_ENC | BLE_GATT_CHR_F_READ_AUTHEN;

const fn part(uuid: &'static ble_uuid16_t, what: usize, flags: u32) -> ble_gatt_chr_def {
    ble_gatt_chr_def {
        uuid: uuid as *const ble_uuid16_t as *const ble_uuid_t,
        access_cb: Some(on_read),
        arg: without_provenance_mut(what),
        descriptors: null_mut(),
        flags,
        min_key_size: 0,
        val_handle: null_mut(),
        cpfd: null_mut(),
    }
}
const END: ble_gatt_chr_def = ble_gatt_chr_def { uuid: null(), access_cb: None, arg: null_mut(), descriptors: null_mut(), flags: 0, min_key_size: 0, val_handle: null_mut(), cpfd: null_mut() };
const fn service(uuid: &'static ble_uuid16_t, parts: *const ble_gatt_chr_def) -> ble_gatt_svc_def {
    ble_gatt_svc_def { type_: BLE_GATT_SVC_TYPE_PRIMARY as u8, uuid: uuid as *const ble_uuid16_t as *const ble_uuid_t, includes: null_mut(), characteristics: parts }
}

struct Fixed<T>(T);
// SAFETY: these tables never change, and the stack only reads them.
unsafe impl<T> Sync for Fixed<T> {}

static INFORMATION_PARTS: Fixed<[ble_gatt_chr_def; 5]> = Fixed([part(&MAKER, 0, READ), part(&MODEL, 1, READ), part(&VERSION, 2, READ), part(&PRODUCT, 3, READ), END]);
static POWER_PARTS: Fixed<[ble_gatt_chr_def; 2]> = Fixed([part(&LEVEL, LEVEL_NOW, READ_SAFE), END]);
static WHICH: Fixed<[ble_gatt_dsc_def; 2]> = Fixed([
    ble_gatt_dsc_def { uuid: &INPUT_WHICH as *const ble_uuid16_t as *const ble_uuid_t, att_flags: (BLE_ATT_F_READ | BLE_ATT_F_READ_ENC) as u8, min_key_size: 0, access_cb: Some(on_read), arg: without_provenance_mut(7) },
    ble_gatt_dsc_def { uuid: null(), att_flags: 0, min_key_size: 0, access_cb: None, arg: null_mut() },
]);
static INPUT_PARTS: Fixed<[ble_gatt_chr_def; 5]> = Fixed([
    part(&INPUT_INFORMATION, 4, READ),
    part(&INPUT_MAP, 5, READ_SAFE),
    part(&INPUT_CONTROL, 6, BLE_GATT_CHR_F_WRITE_NO_RSP),
    // The stack takes the pointer as one it may write through, but never does.
    ble_gatt_chr_def { descriptors: &WHICH.0 as *const _ as *mut ble_gatt_dsc_def, ..part(&INPUT_REPORT, 6, READ_SAFE | BLE_GATT_CHR_F_NOTIFY) },
    END,
]);
static SERVICES: Fixed<[ble_gatt_svc_def; 4]> = Fixed([
    service(&INFORMATION, &INFORMATION_PARTS.0 as *const _),
    service(&POWER, &POWER_PARTS.0 as *const _),
    service(&INPUT, &INPUT_PARTS.0 as *const _),
    ble_gatt_svc_def { type_: BLE_GATT_SVC_TYPE_END as u8, uuid: null(), includes: null_mut(), characteristics: null() },
]);

/// Something small that is no keyboard: "generic cycling computer", by the list of the Bluetooth SIG.
const APPEARANCE: u16 = 0x0481;

/// Everything that has to be said before the stack starts.
///
/// # Safety
/// The stack is there, and its thread is not running yet.
pub unsafe fn prepare() {
    OPEN.store(false, Relaxed);
    SAFE.store(NOBODY, Relaxed);
    // Both sides show a number, and somebody says yes. Nothing less will do, and nothing older.
    let c = &mut *(&raw mut ble_hs_cfg);
    c.sm_io_cap = BLE_SM_IO_CAP_DISP_YES_NO as u8;
    c.set_sm_bonding(1);
    c.set_sm_mitm(1);
    c.set_sm_sc(1);
    c.set_sm_sc_only(1);
    // Both hide behind changing addresses, and tell each other how to recognise them.
    c.sm_our_key_dist = (BLE_SM_PAIR_KEY_DIST_ENC | BLE_SM_PAIR_KEY_DIST_ID) as u8;
    c.sm_their_key_dist = (BLE_SM_PAIR_KEY_DIST_ENC | BLE_SM_PAIR_KEY_DIST_ID) as u8;
    let r = [ble_gatts_count_cfg(&SERVICES.0 as *const _), ble_gatts_add_svcs(&SERVICES.0 as *const _), ble_svc_gap_device_appearance_set(APPEARANCE)];
    if r != [0; 3] {
        log!("iphone: cannot say what the unit is ({r:?})");
    }
    open(false);
}
/// Whether somebody may be paired. At level 1 the stack refuses all of them.
fn open(on: bool) {
    OPEN.store(on, Relaxed);
    // SAFETY: a byte that the stack only reads.
    unsafe { ble_hs_cfg.sm_sec_lvl = if on { 0 } else { 1 } };
}

/// How the stack looks into its memory for keys.
static LOOK_UP: OnceLock<unsafe extern "C" fn(c_int, *const ble_store_key, *mut ble_store_value) -> c_int> = OnceLock::new();
/// It is the only sign of an iPhone that believes to be paired while the unit has forgotten it: the stack does not report that.
extern "C" fn on_look_up(kind: c_int, key: *const ble_store_key, to: *mut ble_store_value) -> c_int {
    let Some(look) = LOOK_UP.get() else { return BLE_HS_ENOENT as c_int };
    // SAFETY: passed on as it came. For this kind the key says whom it is about.
    unsafe {
        let r = look(kind, key, to);
        if r == BLE_HS_ENOENT as c_int && kind == BLE_STORE_OBJ_TYPE_OUR_SEC as c_int && !key.is_null() {
            say(Said::Unknown((*key).sec.peer_addr));
        }
        r
    }
}

// ---- what the stack reports ----

extern "C" fn on_gap(e: *mut ble_gap_event, _: *mut c_void) -> c_int {
    // SAFETY: the stack passes a valid event, and `type_` says which part of the union is filled in.
    unsafe {
        let e = &*e;
        let u = &e.__bindgen_anon_1;
        match e.type_ as u32 {
            BLE_GAP_EVENT_CONNECT => say(Said::Came(u.connect.status, u.connect.conn_handle)),
            BLE_GAP_EVENT_DISCONNECT => {
                let c = u.disconnect.conn.conn_handle;
                let _ = SAFE.compare_exchange(c, NOBODY, Relaxed, Relaxed);
                say(Said::Gone(c, u.disconnect.reason));
            }
            BLE_GAP_EVENT_ADV_COMPLETE => say(Said::Quiet),
            BLE_GAP_EVENT_ENC_CHANGE => {
                // Pairing is what takes most of the stack's own thread.
                crate::tell_stack("bluetooth");
                say(Said::Safe(u.enc_change.conn_handle, u.enc_change.status));
            }
            BLE_GAP_EVENT_PASSKEY_ACTION => say(Said::Compare(u.passkey.conn_handle, u.passkey.params.action, u.passkey.params.numcmp)),
            BLE_GAP_EVENT_REPEAT_PAIRING => {
                // It has been paired before. Only when the rider wants that may the new keys take the place of the old ones.
                let mut d = ble_gap_conn_desc::default();
                if !OPEN.load(Relaxed) || ble_gap_conn_find(u.repeat_pairing.conn_handle, &mut d) != 0 {
                    return BLE_GAP_REPEAT_PAIRING_IGNORE as c_int;
                }
                ble_store_util_delete_peer(&d.peer_id_addr);
                return BLE_GAP_REPEAT_PAIRING_RETRY as c_int;
            }
            BLE_GAP_EVENT_NOTIFY_RX if u.notify_rx.conn_handle == SAFE.load(Relaxed) => {
                say(Said::Data(u.notify_rx.conn_handle, u.notify_rx.attr_handle, copy(u.notify_rx.om, 512)));
            }
            _ => {}
        }
    }
    0
}

/// The parts of the notifications.
const SOURCE: u8 = 1;
const CONTROL: u8 = 2;
const DATA: u8 = 3;
/// And of another service: it tells when the notifications have come or gone, with the rider's permission on the iPhone.
const CHANGES: u8 = 4;
/// The parts of the music: what it says about it, and its keys.
const TUNE: u8 = 5;
const KEYS: u8 = 6;
static OWN_SERVICES: ble_uuid16_t = id(0x1801);
const fn long(value: [u8; 16]) -> ble_uuid128_t {
    ble_uuid128_t { u: ble_uuid_t { type_: BLE_UUID_TYPE_128 as u8 }, value }
}
static NOTIFICATIONS: ble_uuid128_t = long(ancs::SERVICE);
static MUSIC: ble_uuid128_t = long(music::SERVICE);
fn which(u: &ble_uuid_any_t) -> u8 {
    if crate::ble::short(u) == 0x2a05 {
        return CHANGES;
    }
    // SAFETY: every kind begins with the same field, which says what kind it is.
    let v = unsafe { if u.u.type_ as u32 == BLE_UUID_TYPE_128 { u.u128_.value } else { return 0 } };
    [SOURCE, CONTROL, DATA, TUNE, KEYS].into_iter().zip([ancs::SOURCE, ancs::CONTROL, ancs::DATA, music::UPDATE, music::KEYS]).find(|p| p.1 == v).map_or(0, |p| p.0)
}

extern "C" fn on_service(conn: u16, e: *const ble_gatt_error, s: *const ble_gatt_svc, _: *mut c_void) -> c_int {
    // SAFETY: valid during the call if there is one.
    match unsafe { s.as_ref() } {
        Some(s) if well(e) => say(Said::Service(conn, [s.start_handle, s.end_handle])),
        _ => say(Said::Done(conn, outcome(e))),
    }
    0
}
extern "C" fn on_part(conn: u16, e: *const ble_gatt_error, c: *const ble_gatt_chr, _: *mut c_void) -> c_int {
    // SAFETY: as above.
    match unsafe { c.as_ref() } {
        Some(c) if well(e) => say(Said::Part(conn, which(&c.uuid), [c.def_handle, c.val_handle])),
        _ => say(Said::Done(conn, outcome(e))),
    }
    0
}
extern "C" fn on_extra(conn: u16, e: *const ble_gatt_error, _: u16, d: *const ble_gatt_dsc, _: *mut c_void) -> c_int {
    // SAFETY: as above.
    match unsafe { d.as_ref() } {
        Some(d) if well(e) => {
            if crate::ble::short(&d.uuid) == crate::ble::SWITCH {
                say(Said::Switch(conn, d.handle));
            }
        }
        _ => say(Said::Done(conn, outcome(e))),
    }
    0
}
extern "C" fn on_room(conn: u16, e: *const ble_gatt_error, _: u16, _: *mut c_void) -> c_int {
    say(Said::Done(conn, outcome(e)));
    0
}
extern "C" fn on_written(conn: u16, e: *const ble_gatt_error, _: *mut ble_gatt_attr, _: *mut c_void) -> c_int {
    say(Said::Done(conn, outcome(e)));
    0
}
extern "C" fn on_taken(conn: u16, e: *const ble_gatt_error, _: *mut ble_gatt_attr, _: *mut c_void) -> c_int {
    say(Said::Taken(conn, outcome(e)));
    0
}
extern "C" fn on_played(conn: u16, _: *const ble_gatt_error, _: *mut ble_gatt_attr, _: *mut c_void) -> c_int {
    say(Said::Played(conn));
    0
}

// ---- the rider's iPhone ----

/// So long after a connection the iPhone may make it safe by itself. Then it is asked to.
const ASK_US: i64 = 2_000_000;
/// And then it has to be; when it is being paired, somebody has to read and to answer first.
const SAFE_US: i64 = 15_000_000;
const PAIR_US: i64 = 60_000_000;
/// Give the iPhone time to start a new pairing after a failed key lookup.
const ANEW_US: i64 = 6_000_000;
/// Bytes of a message that are enough for a title.
const ROOM: u16 = 100;
/// So long the unit calls quickly.
const QUICK_US: i64 = 30_000_000;

/// What is looked for on the iPhone, one after the other.
#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    /// Where it tells of changes.
    Changes,
    Music,
    Notices,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// Others could still listen.
    Dark,
    /// How long a message may be: with the shortest ones a title is cut off.
    Room,
    /// Where a service is, and its parts.
    Service(What),
    Parts(What),
    /// Where the switch of a part is, and that it is on.
    Switch(u8),
    On(u8),
    Talk,
    /// It does not let its notifications be seen. When to look again.
    Later(i64),
}

struct Link {
    conn: u16,
    since: i64,
    /// It has been asked to make it safe.
    asked: bool,
    comparing: bool,
    /// Since when it is known that it has an old key.
    old_key: Option<i64>,
    step: Step,
    /// Everything between these two belongs to the notifications.
    service: Option<[u16; 2]>,
    parts: Vec<(u8, [u16; 2])>,
    switch: Option<u16>,
    /// It has been asked to tell of changes. Where it does, and that it has.
    told: bool,
    changes: Option<u16>,
    changed: bool,
    ancs: Ancs,
    /// Where the music is, once it was looked for: what it says about it, and its keys.
    tune: Option<Option<[u16; 2]>>,
    ams: Ams,
}
impl Link {
    fn handle(&self, part: u8) -> Option<u16> {
        self.parts.iter().find(|p| p.0 == part).map(|p| p.1[1])
    }
}

pub struct Phone {
    events: Sender<Event>,
    want: Want,
    ready: bool,
    /// The address that never changes, and the key for changing ones that the next iPhone gets.
    own: u8,
    fresh: [u8; 16],
    /// How the unit calls: for everybody? and quickly?
    calls: Option<(bool, bool)>,
    quick: i64,
    /// Not before this, after it was refused.
    call_from: i64,
    link: Option<Link>,
    /// NimBLE can look for a key before passing on its connection event.
    missing_key: Option<(ble_addr_t, i64)>,
    /// How often it has refused to let its notifications be seen.
    refused: u32,
}

impl Phone {
    pub fn new(events: Sender<Event>) -> Self {
        Self { events, want: Want::Nothing, ready: false, own: 0, fresh: [0; 16], calls: None, quick: 0, call_from: 0, link: None, missing_key: None, refused: 0 }
    }
    fn tell(&self, e: PhoneEvent) {
        let _ = self.events.send(Event::Phone(e));
    }

    /// The stack is up and knows nobody.
    pub fn ready(&mut self, own: u8) {
        self.lost();
        (self.ready, self.own, self.calls) = (true, own, None);
        // Only now: the stack sets up its memory while it starts.
        // SAFETY: the stack is up, nobody is connected yet, and it only reads this.
        unsafe {
            let c = &mut *(&raw mut ble_hs_cfg);
            if let Some(f) = c.store_read_cb {
                LOOK_UP.get_or_init(|| f);
                c.store_read_cb = Some(on_look_up);
            }
        }
        self.quick = clock() + QUICK_US;
        self.hide();
        self.trust();
    }
    pub fn restarted(&mut self) {
        self.ready = false;
        self.lost();
    }
    fn lost(&mut self) {
        self.missing_key = None;
        SAFE.store(NOBODY, Relaxed);
        if let Some(l) = self.link.take() {
            if l.step != Step::Dark {
                self.tell(PhoneEvent::Down);
            }
        }
    }

    /// The key by which the iPhone recognises the unit, if it has got one.
    fn identity(&self) -> Option<&[u8; 16]> {
        match &self.want {
            Want::Pair => Some(&self.fresh),
            Want::Keep(b, _) => b.own.as_ref(),
            Want::Nothing => None,
        }
    }
    /// Changes the unit's own address from now on, in a way that only this iPhone can follow. It has to be done first: the
    /// stack forgets how to recognise others.
    fn hide(&self) {
        if let (true, Some(k)) = (self.ready, self.identity()) {
            // SAFETY: the stack is up and copies the key.
            let r = unsafe { ble_hs_pvcy_set_our_irk(k.as_ptr()) };
            if r != 0 {
                log!("iphone: the address cannot change ({r})");
            }
        }
    }

    /// Gives the stack the keys of the rider's iPhone.
    fn trust(&self) {
        let (true, Want::Keep(b, _)) = (self.ready, &self.want) else { return };
        let keys = |theirs: bool| {
            let mut v = ble_store_value_sec { peer_addr: ble_addr_t { type_: b.kind, val: b.addr }, key_size: 16, ltk: b.key, ..Default::default() };
            v.set_ltk_present(1);
            v.set_authenticated(1);
            v.set_sc(1);
            if theirs && b.irk != [0; 16] {
                v.irk = b.irk;
                v.set_irk_present(1);
            }
            v
        };
        // SAFETY: the stack is up and copies them.
        let r = unsafe { [ble_store_write_our_sec(&keys(false)), ble_store_write_peer_sec(&keys(true))] };
        if r != [0; 2] {
            log!("iphone: the keys are not taken ({r:?})");
        }
    }

    pub fn want(&mut self, w: Want) {
        if w == self.want {
            return;
        }
        let old = std::mem::replace(&mut self.want, w);
        self.missing_key = None;
        open(self.want == Want::Pair);
        if let (Want::Keep(a, _), Want::Keep(b, may)) = (&old, &self.want) {
            if a == b {
                if let Some(l) = &mut self.link {
                    l.ancs.allow(may.clone());
                }
                return;
            }
        }
        self.quick = clock() + QUICK_US;
        if self.want == Want::Pair {
            // SAFETY: fills the array. The radio is on, so these are real random numbers.
            unsafe { esp_fill_random(self.fresh.as_mut_ptr().cast(), self.fresh.len()) };
        }
        if !self.ready {
            return;
        }
        // The one that has just been paired stays connected.
        let same = matches!(&self.want, Want::Keep(b, _) if old == Want::Pair && self.link.as_ref().is_some_and(|l| bond(l.conn, b.own).as_ref() == Some(b)));
        if same {
            return self.listen();
        }
        if let Some(l) = &self.link {
            self.end(l.conn);
        }
        // Nobody else is known from now on.
        // SAFETY: the stack is up.
        unsafe {
            if let Want::Keep(b, _) = &old {
                ble_gap_unpair(&ble_addr_t { type_: b.kind, val: b.addr });
            }
            ble_store_clear();
        }
        self.hide();
        self.trust();
    }

    /// The rider has compared the numbers.
    pub fn answer(&mut self, same: bool) {
        let Some(l) = self.link.as_mut().filter(|l| l.comparing) else { return };
        l.comparing = false;
        let mut io = ble_sm_io { action: BLE_SM_IOACT_NUMCMP as u8, ..Default::default() };
        io.__bindgen_anon_1.numcmp_accept = same as u8;
        // SAFETY: the stack copies it.
        let r = unsafe { ble_sm_inject_io(l.conn, &mut io) };
        if r != 0 {
            log!("iphone: the answer came too late ({r})");
        }
    }

    /// The rider answers a call, or declines it.
    pub fn act(&mut self, uid: u32, answer: bool) {
        if let Some(l) = self.link.as_mut().filter(|l| l.step == Step::Talk) {
            l.ancs.act(uid, answer);
        }
    }

    /// The rider presses a key for the music.
    pub fn key(&mut self, k: Key) {
        if let Some(l) = self.link.as_mut().filter(|l| l.tune.flatten().is_some()) {
            l.ams.press(k);
        }
    }

    fn end(&self, conn: u16) {
        // SAFETY: a number the stack gave us; at worst it knows it no more. 0x13: ended by the user.
        unsafe { ble_gap_terminate(conn, 0x13) };
    }

    /// Calls, so that the iPhone finds the unit: everybody's while it is being paired, then only the rider's knows it.
    fn call(&mut self) {
        let open = match self.want {
            Want::Pair => Some(true),
            Want::Keep(..) => Some(false),
            Want::Nothing => None,
        };
        let how = open.filter(|_| self.link.is_none()).map(|o| (o, clock() < self.quick));
        if !self.ready || how == self.calls || clock() < self.call_from {
            return;
        }
        if self.calls.take().is_some() {
            // SAFETY: the stack is up.
            unsafe { ble_gap_adv_stop() };
        }
        let Some((open, quick)) = how else { return };
        // To be seen by everybody or not, never over the old kind of Bluetooth; an input device; and what it would like to
        // find on the other side. There is just room for a short name.
        let mut d = vec![2, 1, if open { 6 } else { 4 }, 3, 3, 0x12, 0x18, 17, 0x15];
        d.extend_from_slice(&ancs::SERVICE);
        // The whole name, the power it sends with, and what it looks like. An address that changes hides nothing if the name
        // is always the same, and the one that is paired does not need it.
        let mut more = vec![];
        let hides = self.identity().is_some();
        if open || !hides {
            d.extend_from_slice(b"\x05\x08velo");
            more.extend_from_slice(b"\x08\x09velo-rs\x02\x0a\x09\x03\x19");
            more.extend_from_slice(&APPEARANCE.to_le_bytes());
        }
        let own = if hides { BLE_OWN_ADDR_RPA_PUBLIC_DEFAULT as u8 } else { self.own };
        // In steps of 0.625 ms. These are times at which an iPhone is likely to listen.
        let every = if quick { 32 } else { 668 };
        let p = ble_gap_adv_params { conn_mode: BLE_GAP_CONN_MODE_UND as u8, disc_mode: if open { BLE_GAP_DISC_MODE_GEN } else { BLE_GAP_DISC_MODE_NON } as u8, itvl_min: every, itvl_max: every, ..Default::default() };
        // SAFETY: the stack copies all of it; the callback is a plain function. No end is set.
        let r = unsafe {
            match ble_gap_adv_set_data(d.as_ptr(), d.len() as c_int) {
                0 => match ble_gap_adv_rsp_set_data(more.as_ptr(), more.len() as c_int) {
                    0 => ble_gap_adv_start(own, null(), i32::MAX, &p, Some(on_gap), null_mut()),
                    r => r,
                },
                r => r,
            }
        };
        if r == 0 {
            self.calls = how;
        } else {
            self.call_from = clock() + 3_000_000;
            log!("iphone: cannot call ({r})");
        }
    }

    /// Looks for the notifications, and first for what has not been looked for yet.
    fn listen(&mut self) {
        let Want::Keep(_, may) = &self.want else { return };
        let Some(l) = &mut self.link else { return };
        l.ancs.start_over();
        l.ancs.allow(may.clone());
        let first = match (std::mem::replace(&mut l.told, true), l.tune) {
            // The iPhone mostly begins with that itself.
            // SAFETY: a number the stack gave us; 0 if it knows it no more.
            (false, _) if unsafe { ble_att_mtu(l.conn) } < ROOM => return self.go(Step::Room),
            (false, _) => What::Changes,
            (_, None) => What::Music,
            _ => What::Notices,
        };
        self.look(first);
    }
    fn look(&mut self, w: What) {
        let Some(l) = &mut self.link else { return };
        (l.service, l.switch) = (None, None);
        l.parts.clear();
        self.go(Step::Service(w));
    }
    /// The music has been looked for, and is there or not. Without it the notifications are shown all the same.
    fn has_music(&mut self, at: Option<[u16; 2]>) {
        let Some(l) = &mut self.link else { return };
        l.tune = Some(at);
        match at {
            Some(_) => l.ams.begin(),
            None => self.tell(PhoneEvent::Music(None)),
        }
        self.look(What::Notices);
    }
    fn go(&mut self, s: Step) {
        let Some(l) = &mut self.link else { return };
        l.step = s;
        let (c, none) = (l.conn, null_mut());
        let switch = if let Step::On(_) = s { l.switch.take() } else { None };
        // Up to the next part, or to the end of all of them.
        let ends = |part: u8| {
            let at = l.handle(part)?;
            let next = l.parts.iter().map(|p| p.1[0]).filter(|h| *h > at).min();
            Some((at, next.map_or(l.service?[1], |h| h - 1)))
        };
        // SAFETY: the stack copies what is written; the callbacks are plain functions.
        let r = undisturbed(|| unsafe {
            match s {
                Step::Dark | Step::Talk | Step::Later(_) => 0,
                Step::Room => ble_gattc_exchange_mtu(c, Some(on_room), none),
                Step::Service(w) => {
                    let id = match w {
                        What::Changes => &OWN_SERVICES as *const _ as *const _,
                        What::Music => &MUSIC as *const _ as *const _,
                        What::Notices => &NOTIFICATIONS as *const _ as *const _,
                    };
                    ble_gattc_disc_svc_by_uuid(c, id, Some(on_service), none)
                }
                Step::Parts(_) => l.service.map_or(-1, |s| ble_gattc_disc_all_chrs(c, s[0], s[1], Some(on_part), none)),
                Step::Switch(part) => ends(part).map_or(-1, |(a, b)| ble_gattc_disc_all_dscs(c, a, b, Some(on_extra), none)),
                // Of changes it tells in a way that has to be confirmed, which the stack does.
                Step::On(part) => switch.map_or(-1, |h| ble_gattc_write_flat(c, h, [if part == CHANGES { 2u8 } else { 1 }, 0].as_ptr().cast(), 2, Some(on_written), none)),
            }
        });
        if r != 0 && s == Step::Room {
            // It has just been asked by the other side. It works without, too.
            self.look(What::Changes);
        } else if r != 0 {
            log!("iphone: step {s:?} fails ({r})");
            self.refuse();
        }
    }
    /// Its notifications cannot be seen: the rider has not allowed it yet, perhaps. It is asked again.
    fn refuse(&mut self) {
        self.refused += 1;
        let wait = match self.refused {
            ..=20 => 3,
            ..=60 => 10,
            _ => 60,
        };
        if self.refused % 20 == 1 {
            log!("iphone: does not let its notifications be seen");
        }
        if let Some(l) = &mut self.link {
            l.step = Step::Later(clock() + wait * 1_000_000);
        }
        self.tell(PhoneEvent::Access(false));
    }
    /// A question has been answered.
    fn answered(&mut self, status: c_int) {
        let Some(l) = &mut self.link else { return };
        match l.step {
            Step::Room => self.look(What::Changes),
            Step::Service(c) if l.service.is_some() => self.go(Step::Parts(c)),
            Step::Parts(What::Changes) if l.handle(CHANGES).is_some() => self.go(Step::Switch(CHANGES)),
            Step::Parts(What::Music) if [TUNE, KEYS].iter().all(|p| l.handle(*p).is_some()) => self.go(Step::Switch(TUNE)),
            Step::Parts(What::Notices) if [SOURCE, CONTROL, DATA].iter().all(|p| l.handle(*p).is_some()) => self.go(Step::Switch(DATA)),
            Step::Switch(part) if l.switch.is_some() => self.go(Step::On(part)),
            Step::On(CHANGES) => {
                l.changes = l.handle(CHANGES).filter(|_| status == 0);
                self.look(What::Music);
            }
            // It does not tell of changes. Then it is only asked again now and then.
            Step::Service(What::Changes) | Step::Parts(What::Changes) | Step::Switch(CHANGES) => self.look(What::Music),
            Step::On(TUNE) if status == 0 => self.go(Step::Switch(KEYS)),
            // Whether it says which keys can be used does not matter so much.
            Step::On(KEYS) => {
                let at = l.handle(TUNE).zip(l.handle(KEYS)).map(|(a, b)| [a, b]);
                self.has_music(at);
            }
            Step::Service(What::Music) | Step::Parts(What::Music) | Step::Switch(TUNE | KEYS) | Step::On(TUNE) => self.has_music(None),
            Step::On(DATA) if status == 0 => self.go(Step::Switch(SOURCE)),
            Step::On(SOURCE) if status == 0 => {
                self.go(Step::Talk);
                self.refused = 0;
                log!("iphone: its notifications can be seen");
                self.tell(PhoneEvent::Access(true));
                self.relax();
            }
            Step::Service(_) | Step::Parts(_) | Step::Switch(_) | Step::On(_) => self.refuse(),
            Step::Dark | Step::Talk | Step::Later(_) => {}
        }
    }
    /// Now there is little to say: they meet six times a second, and the unit may miss two of three.
    fn relax(&self) {
        let Some(l) = &self.link else { return };
        // In steps of 1.25 and 10 ms.
        let p = ble_gap_upd_params { itvl_min: 120, itvl_max: 132, latency: 2, supervision_timeout: 600, min_ce_len: 0, max_ce_len: 0 };
        // SAFETY: the stack copies it. The iPhone may refuse.
        let r = unsafe { ble_gap_update_params(l.conn, &p) };
        if r != 0 {
            log!("iphone: cannot ask for more rest ({r})");
        }
    }

    pub fn take(&mut self, s: Said) {
        let mine = |c: u16| self.link.as_ref().is_some_and(|l| l.conn == c);
        match s {
            Said::Came(status, conn) => {
                self.calls = None;
                if status != 0 {
                    return log!("iphone: an attempt to connect failed ({status})");
                }
                if self.link.is_some() || self.want == Want::Nothing {
                    return self.end(conn);
                }
                log!("iphone: somebody is there");
                let now = clock();
                let old_key = self.missing_key.take()
                    .filter(|(who, at)| now - at < ANEW_US && same_peer(conn, *who))
                    .map(|_| now);
                self.link = Some(Link { conn, since: now, asked: false, comparing: false, old_key, step: Step::Dark, service: None, parts: vec![], switch: None, told: false, changes: None, changed: false, ancs: Ancs::new(Default::default()), tune: None, ams: Ams::default() });
                if self.want == Want::Pair {
                    self.tell(PhoneEvent::Near);
                }
            }
            Said::Gone(conn, why) if mine(conn) => {
                let Some(l) = &self.link else { return };
                log!("iphone: gone after {} s ({why}), at {:?}", (clock() - l.since) / 1_000_000, l.step);
                let why = if l.comparing { Some(Why::Declined) } else { l.old_key.map(|_| Why::OldKeys) };
                self.lost();
                if let Some(why) = why.filter(|_| self.want == Want::Pair) {
                    self.tell(PhoneEvent::Failed(why));
                }
                self.quick = clock() + QUICK_US;
            }
            Said::Unknown(who) if self.want == Want::Pair => {
                match &mut self.link {
                    Some(l) if l.step == Step::Dark && same_peer(l.conn, who) => {
                        l.old_key.get_or_insert_with(clock);
                    }
                    None => self.missing_key = Some((who, clock())),
                    _ => {}
                }
            }
            Said::Compare(conn, action, number) if mine(conn) => {
                if action as u32 != BLE_SM_IOACT_NUMCMP || self.want != Want::Pair {
                    // Somebody could be in between and nobody would notice.
                    log!("iphone: pairs in another way ({action})");
                    self.tell(PhoneEvent::Failed(Why::Weak));
                    return self.end(conn);
                }
                if let Some(l) = &mut self.link {
                    l.old_key = None;
                    l.comparing = true;
                }
                self.tell(PhoneEvent::Compare(number));
            }
            Said::Safe(conn, status) if mine(conn) => self.safe(conn, status),
            Said::Quiet => self.calls = None,
            Said::Service(conn, s) if mine(conn) => self.link.iter_mut().for_each(|l| l.service = l.service.or(Some(s))),
            Said::Part(conn, which, h) if mine(conn) => self.link.iter_mut().filter(|l| l.parts.len() < 20).for_each(|l| l.parts.push((which, h))),
            Said::Switch(conn, h) if mine(conn) => self.link.iter_mut().for_each(|l| l.switch = l.switch.or(Some(h))),
            Said::Done(conn, status) if mine(conn) => self.answered(status),
            Said::Taken(conn, status) if mine(conn) => {
                if let Some(l) = &mut self.link {
                    l.ancs.on_taken(status == 0);
                }
                // Not there any more: the rider has taken the permission back.
                if [1, 0x0a].contains(&(status - BLE_HS_ERR_ATT_BASE as c_int)) {
                    self.refuse();
                }
            }
            Said::Played(conn) if mine(conn) => self.link.iter_mut().for_each(|l| l.ams.on_taken()),
            Said::Data(conn, h, d) if mine(conn) => {
                let Some(l) = self.link.as_mut().filter(|l| l.step != Step::Dark) else { return };
                if Some(h) == l.changes {
                    l.changed = true;
                } else if Some(h) == l.handle(SOURCE) {
                    l.ancs.on_source(&d, now_ms());
                } else if Some(h) == l.handle(DATA) {
                    l.ancs.on_data(&d);
                } else if let Some([tune, keys]) = l.tune.flatten() {
                    if h == tune {
                        l.ams.on_update(&d, now_ms());
                    } else if h == keys {
                        l.ams.on_keys(&d);
                    }
                }
            }
            _ => {}
        }
    }
    /// Nobody can listen, and it is the right one; or not.
    fn safe(&mut self, conn: u16, status: c_int) {
        let pairs = self.want == Want::Pair;
        let found = if status == 0 { bond(conn, self.identity().copied()) } else { None };
        match (&self.want, found) {
            (Want::Pair, Some(b)) => {
                log!("iphone: paired");
                self.first(conn);
                self.tell(PhoneEvent::Paired(Box::new(b)));
            }
            (Want::Keep(b, _), Some(f)) if b.addr == f.addr && b.key == f.key => {
                log!("iphone: connected safely after {} ms", self.link.as_ref().map_or(0, |l| (clock() - l.since) / 1000));
                self.first(conn);
                self.listen();
            }
            _ => {
                log!("iphone: not safe ({status})");
                self.link.iter_mut().for_each(|l| l.comparing = false);
                // The codes of the stack: base 0x400 for our side of pairing and 0x500 for the other's.
                let why = match status {
                    0 => Why::Weak,
                    s if s == BLE_HS_ETIMEOUT as c_int => Why::Nobody,
                    s if s == (BLE_HS_ERR_HCI_BASE + ble_error_codes_BLE_ERR_PINKEY_MISSING) as c_int => Why::OldKeys,
                    // The requirements of one of both cannot be met.
                    0x403 | 0x406 | 0x503 | 0x506 => Why::Weak,
                    _ => Why::Declined,
                };
                if pairs {
                    self.tell(PhoneEvent::Failed(why));
                }
                self.end(conn);
            }
        }
    }
    fn first(&mut self, conn: u16) {
        SAFE.store(conn, Relaxed);
        if let Some(l) = &mut self.link {
            (l.step, l.comparing) = (Step::Later(i64::MAX), false);
        }
        self.tell(PhoneEvent::Up);
    }

    /// Everything that is due. Often.
    pub fn step(&mut self) {
        self.call();
        let now = clock();
        let Some(l) = &mut self.link else { return };
        let conn = l.conn;
        if l.changed && matches!(l.step, Step::Talk | Step::Later(_)) {
            log!("iphone: something has changed there");
            // It may say so several times, one after the other.
            (l.changed, l.step, l.tune) = (false, Step::Later(now + 300_000), None);
        }
        // Bluetooth allows one question at a time, whatever it is about.
        if matches!(l.step, Step::Talk | Step::Later(_)) && l.ancs.idle() {
            if let Some((w, at)) = l.tune.flatten().and_then(|at| Some((l.ams.next()?, at))) {
                let (h, d) = match w {
                    Write::Update(d) => (at[0], d),
                    Write::Key(k) => (at[1], vec![k]),
                };
                // SAFETY: the stack copies it.
                if undisturbed(|| unsafe { ble_gattc_write_flat(conn, h, d.as_ptr().cast(), d.len() as u16, Some(on_played), null_mut()) }) != 0 {
                    l.ams.on_taken();
                }
            }
        }
        if let Some(m) = l.tune.flatten().and_then(|_| l.ams.news(now_ms())) {
            let _ = self.events.send(Event::Phone(PhoneEvent::Music(Some(Box::new(m)))));
        }
        let busy = l.ams.busy();
        match l.step {
            Step::Dark => {
                let age = now - l.since;
                let most = if self.want == Want::Pair { PAIR_US } else { SAFE_US };
                if l.old_key.is_some_and(|t| now - t > ANEW_US) && !l.comparing {
                    log!("iphone: has an old key");
                    // The rest is said when it is gone.
                    self.end(conn);
                } else if age > most {
                    // One that knows the address of the rider's iPhone, but not its keys, is this iPhone: it has forgotten us.
                    let mut d = ble_gap_conn_desc::default();
                    // SAFETY: the stack fills it in.
                    let known = unsafe { ble_gap_conn_find(conn, &mut d) } == 0 && matches!(&self.want, Want::Keep(b, _) if b.addr == d.peer_id_addr.val);
                    log!("iphone: does not make it safe{}", if known { ", it has forgotten the unit" } else { "" });
                    l.since = now;
                    if known {
                        self.tell(PhoneEvent::Forgotten);
                    }
                    self.end(conn);
                } else if age > ASK_US && !l.asked {
                    l.asked = true;
                    // SAFETY: a number the stack gave us. It does nothing if that is going on already.
                    let r = unsafe { ble_gap_security_initiate(conn) };
                    log!("iphone: asked to make it safe ({r})");
                }
            }
            Step::Later(t) if now > t && !busy => self.listen(),
            Step::Talk if !busy => {
                let ask = l.ancs.next(now_ms()).zip(l.handle(CONTROL));
                if let Some((q, h)) = ask {
                    // One that does not fit would be cut off, and never answered: the iPhone hangs up half a minute later.
                    // SAFETY: a number the stack gave us; and it copies the question.
                    let fits = q.len() + 3 <= unsafe { ble_att_mtu(conn) } as usize;
                    if !fits || undisturbed(|| unsafe { ble_gattc_write_flat(conn, h, q.as_ptr().cast(), q.len() as u16, Some(on_taken), null_mut()) }) != 0 {
                        l.ancs.on_taken(false);
                    }
                }
                while let Some(n) = l.ancs.news() {
                    // What it is, but neither who nor what.
                    log!("iphone: {n:?}");
                    let _ = self.events.send(Event::Phone(PhoneEvent::News(n)));
                }
            }
            _ => {}
        }
    }
}

fn same_peer(conn: u16, who: ble_addr_t) -> bool {
    let mut desc = ble_gap_conn_desc::default();
    // SAFETY: NimBLE writes the descriptor for an open connection.
    let found = unsafe { ble_gap_conn_find(conn, &mut desc) } == 0;
    found && desc.peer_id_addr.type_ == who.type_ && desc.peer_id_addr.val == who.val
}

/// The keys of a connection, if it is as safe as it should be. `own` is the one that the iPhone has got for the unit.
fn bond(conn: u16, own: Option<[u8; 16]>) -> Option<Bond> {
    let mut d = ble_gap_conn_desc::default();
    let (mut ours, mut theirs) = (ble_store_value_sec::default(), ble_store_value_sec::default());
    // SAFETY: the stack fills in all three.
    unsafe {
        if ble_gap_conn_find(conn, &mut d) != 0 {
            return None;
        }
        let key = ble_store_key_sec { peer_addr: d.peer_id_addr, idx: 0 };
        if ble_store_read_our_sec(&key, &mut ours) != 0 || ble_store_read_peer_sec(&key, &mut theirs) != 0 {
            return None;
        }
    }
    let s = &d.sec_state;
    let good = s.encrypted() == 1 && s.authenticated() == 1 && s.bonded() == 1 && s.key_size() == 16 && ours.ltk_present() == 1 && ours.sc() == 1;
    good.then(|| Bond { addr: d.peer_id_addr.val, kind: d.peer_id_addr.type_ & 1, key: ours.ltk, irk: if theirs.irk_present() == 1 { theirs.irk } else { [0; 16] }, own })
}
