//! Fetching files over HTTPS on connections that stay open: setting one up takes this chip about a second.
use esp_idf_svc::sys::*;
use std::ffi::CString;
use crate::tiles::wait_for_room;
use velo_core::memory::{patient, room, NO_ROOM};
use velo_core::online::USER_AGENT;

/// More than any map tile; a guard against running out of memory.
const MAX_BODY: usize = 1 << 20;

// SAFETY: used by one thread at a time, and the library does not mind which.
unsafe impl Send for Http {}
pub struct Http {
    client: esp_http_client_handle_t,
    // Boxed, because the C side keeps its address.
    body: Box<Vec<u8>>,
    /// Of the last answer: microseconds until its first line was there, and until all of it was.
    pub spent: [u32; 2],
}

unsafe extern "C" fn on_event(e: *mut esp_http_client_event_t) -> esp_err_t {
    let e = &*e;
    if e.event_id == esp_http_client_event_id_t_HTTP_EVENT_ON_DATA && e.data_len > 0 {
        let body = &mut *(e.user_data as *mut Vec<u8>);
        let part = std::slice::from_raw_parts(e.data as *const u8, e.data_len as usize);
        // Where there is no memory, this one answer is lost and not the whole program.
        if body.len() + part.len() > MAX_BODY || room(body, part.len()).is_err() {
            return ESP_FAIL;
        }
        body.extend_from_slice(part);
    }
    ESP_OK
}

impl Http {
    pub fn new(url: &str) -> Result<Self, String> {
        let mut body = Box::new(Vec::new());
        let url = CString::new(url).map_err(|_| "bad address")?;
        let agent = CString::new(USER_AGENT).map_err(|_| "bad name")?;
        let cfg = esp_http_client_config_t {
            url: url.as_ptr(),
            user_agent: agent.as_ptr(),
            event_handler: Some(on_event),
            user_data: &mut *body as *mut Vec<u8> as *mut _,
            // The server has to prove who it is.
            crt_bundle_attach: Some(esp_crt_bundle_attach),
            timeout_ms: 15_000,
            buffer_size: 4096,
            buffer_size_tx: 1024,
            keep_alive_enable: true,
            ..Default::default()
        };
        // SAFETY: the client copies the strings; `body` is boxed and outlives the client (see `drop`).
        let client = unsafe { esp_http_client_init(&cfg) };
        if client.is_null() { Err("no memory for the connection".into()) } else { Ok(Self { client, body, spent: [0; 2] }) }
    }

    /// Sends a request without waiting; `answer` collects what comes back. In between, others can be sent on
    /// other connections. A connection used this way must not be used with `get`.
    pub fn ask(&mut self, url: &str) -> Result<(), String> {
        let url = CString::new(url).map_err(|_| "bad address")?;
        self.body.clear();
        // SAFETY: as in `get`; `on_event` runs only inside the calls here and in `answer`.
        unsafe {
            esp!(esp_http_client_set_url(self.client, url.as_ptr())).map_err(|e| e.to_string())?;
            esp!(esp_http_client_set_header(self.client, c"Accept-Encoding".as_ptr(), c"gzip".as_ptr())).map_err(|e| e.to_string())?;
            esp!(esp_http_client_open(self.client, 0)).map_err(|e| {
                esp_http_client_close(self.client);
                e.to_string()
            })
        }
    }

    /// Reads the answer. Once its length is known, `room` is asked for that much memory, and what it gives is
    /// handed on with the content.
    pub fn answer<R>(&mut self, share: impl Fn(usize) -> R) -> Result<(u16, (Vec<u8>, R)), String> {
        // `on_event` keeps the content; this is where the library wants to put its own copy.
        let mut copy = [0u8; 2048];
        // SAFETY: the library writes at most the given length, and forgets the address before it returns.
        unsafe {
            let t = crate::now_us();
            let len = esp_http_client_fetch_headers(self.client);
            let first = crate::now_us();
            self.spent = [(first - t) as u32, 0];
            let mut good = len >= 0;
            // Without a length, it is as much as a large tile has.
            let share = share(if len > 0 { len as usize } else { 512 << 10 });
            good &= (len as usize) <= MAX_BODY;
            if good && patient(Some(wait_for_room), || velo_core::memory::exactly(&mut self.body, len as usize).is_ok()).is_err() {
                esp_http_client_close(self.client);
                return Err(NO_ROOM.into());
            }
            while good {
                match esp_http_client_read(self.client, copy.as_mut_ptr() as *mut _, copy.len() as i32) {
                    0 => break,
                    n => good = n > 0,
                }
            }
            self.spent[1] = (crate::now_us() - first) as u32;
            if !good || !esp_http_client_is_complete_data_received(self.client) {
                esp_http_client_close(self.client);
                return Err("no complete answer".into());
            }
            Ok((esp_http_client_get_status_code(self.client) as u16, (std::mem::take(&mut *self.body), share)))
        }
    }

    /// Status and content.
    pub fn get(&mut self, url: &str, gzip: bool) -> Result<(u16, &[u8]), String> {
        let url = CString::new(url).map_err(|_| "bad address")?;
        self.body.clear();
        // SAFETY: the handle is valid until `drop`; strings outlive the calls; `on_event` runs only inside
        // `perform`, while nothing else touches `body`.
        unsafe {
            esp!(esp_http_client_set_url(self.client, url.as_ptr())).map_err(|e| e.to_string())?;
            if gzip {
                esp!(esp_http_client_set_header(self.client, c"Accept-Encoding".as_ptr(), c"gzip".as_ptr())).map_err(|e| e.to_string())?;
            }
            if let Err(e) = esp!(esp_http_client_perform(self.client)) {
                // Start the next request on a fresh connection.
                esp_http_client_close(self.client);
                return Err(e.to_string());
            }
            Ok((esp_http_client_get_status_code(self.client) as u16, &self.body))
        }
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        // SAFETY: released once; `body` is dropped after this.
        unsafe { esp_http_client_cleanup(self.client) };
    }
}

// SAFETY: as for `Http`: one thread at a time.
unsafe impl Send for Stream {}
/// A file that is used while it arrives, whatever its size.
pub struct Stream {
    client: esp_http_client_handle_t,
    url: CString,
    pub head: Box<Head>,
    buf: Vec<u8>,
}
/// What the server says about it.
#[derive(Default, Clone, Debug)]
pub struct Head {
    pub status: u16,
    /// The server's mark for this edition of the file.
    pub edition: String,
    /// Unix time.
    pub date: u32,
    /// Of the whole file, also if only the rest of it comes.
    pub size: u64,
    /// Where the file is instead, if the server says so.
    pub moved: String,
}

unsafe extern "C" fn on_header(e: *mut esp_http_client_event_t) -> esp_err_t {
    let e = &*e;
    if e.event_id == esp_http_client_event_id_t_HTTP_EVENT_ON_HEADER && !e.header_key.is_null() && !e.header_value.is_null() {
        let head = &mut *(e.user_data as *mut Head);
        let text = |p| std::ffi::CStr::from_ptr(p).to_string_lossy();
        let (key, value) = (text(e.header_key), text(e.header_value));
        match &*key.to_ascii_lowercase() {
            "etag" => head.edition = value.into(),
            "location" => head.moved = value.into(),
            "last-modified" => head.date = velo_core::package::date(&value).unwrap_or(0),
            "content-range" => head.size = value.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(0),
            _ => {}
        }
    }
    ESP_OK
}

extern "C" {
    fn dns_clear_cache();
}
unsafe extern "C" fn forget_addresses(_: *mut std::ffi::c_void) -> esp_err_t {
    dns_clear_cache();
    ESP_OK
}

impl Stream {
    /// Asks for a file from byte `from` on, up to `to` if it is given; or, if the server has another edition than `edition` by
    /// now, for all of it.
    /// `form` is a question to send along, if there is one, and what tells that the answer is no longer wanted.
    pub fn open(url: &str, from: u64, to: Option<u64>, edition: &str, form: Option<(&str, &dyn Fn() -> bool)>) -> Result<Self, String> {
        let mut head = Box::new(Head::default());
        let bad = |_| "bad address".to_string();
        let (url, agent) = (CString::new(url).map_err(bad)?, CString::new(USER_AGENT).map_err(bad)?);
        let cfg = esp_http_client_config_t {
            url: url.as_ptr(),
            user_agent: agent.as_ptr(),
            keep_alive_enable: true,
            method: if form.is_some() { esp_http_client_method_t_HTTP_METHOD_POST } else { esp_http_client_method_t_HTTP_METHOD_GET },
            event_handler: Some(on_header),
            user_data: &mut *head as *mut Head as *mut _,
            crt_bundle_attach: Some(esp_crt_bundle_attach),
            timeout_ms: if form.is_some() { 5_000 } else { 15_000 },
            buffer_size: 8192,
            // GitHub sends one on to an address of almost 1,000 characters.
            buffer_size_tx: 2048,
            ..Default::default()
        };
        let mut buf = Vec::new();
        velo_core::memory::exactly(&mut buf, 16 << 10).map_err(|_| "there is not enough memory")?;
        buf.resize(16 << 10, 0);
        // SAFETY: the client copies the strings; `head` is boxed and outlives the client (see `drop`).
        let client = unsafe { esp_http_client_init(&cfg) };
        if client.is_null() {
            return Err("no memory for the connection".into());
        }
        let mut s = Self { client, url, head, buf };
        if form.is_some() {
            s.set(c"Content-Type", "application/x-www-form-urlencoded")?;
        } else {
            s.range(from, to, edition)?;
        }
        let (form, stopped) = form.map_or((&b""[..], None), |f| (f.0.as_bytes(), Some(f.1)));
        // SAFETY: the handle is valid; `form` outlives the call; `on_header` runs only inside the calls here and in `read`.
        unsafe {
            esp!(esp_http_client_open(client, form.len() as i32)).map_err(|e| e.to_string())?;
            if !form.is_empty() && esp_http_client_write(client, form.as_ptr() as *const _, form.len() as i32) != form.len() as i32 {
                return Err("the connection broke".into());
            }
            // Whoever is asked a question may have to think.
            let mut len = esp_http_client_fetch_headers(client);
            let mut slices = 1;
            while len == -(ESP_ERR_HTTP_EAGAIN as i64) && slices < 3 && stopped.is_some_and(|s| !s()) {
                len = esp_http_client_fetch_headers(client);
                slices += 1;
            }
            if len < 0 {
                return Err("no answer".into());
            }
            s.head.status = esp_http_client_get_status_code(client) as u16;
            if s.head.size == 0 {
                s.head.size = len as u64;
            }
        }
        Ok(s)
    }
    fn set(&self, key: &std::ffi::CStr, value: &str) -> Result<(), String> {
        let v = CString::new(value).map_err(|_| "bad address")?;
        // SAFETY: the client copies both.
        esp!(unsafe { esp_http_client_set_header(self.client, key.as_ptr(), v.as_ptr()) }).map_err(|e| e.to_string())
    }
    /// Always, because the answer to it has the size of the whole.
    fn range(&self, from: u64, to: Option<u64>, edition: &str) -> Result<(), String> {
        self.set(c"Range", &format!("bytes={from}-{}", to.map_or(String::new(), |t| (t.max(from + 1) - 1).to_string())))?;
        if edition.is_empty() { Ok(()) } else { self.set(c"If-Range", edition) }
    }
    /// Asks for another part of the same file on the same connection, once everything of the last one has been read: that
    /// saves setting one up. Fails if the server has another edition by now.
    pub fn again(&mut self, from: u64, to: u64) -> Result<(), String> {
        let edition = self.head.edition.clone();
        self.range(from, Some(to), &edition)?;
        // SAFETY: as in `open`.
        unsafe {
            esp!(esp_http_client_set_url(self.client, self.url.as_ptr())).map_err(|e| e.to_string())?;
            esp!(esp_http_client_open(self.client, 0)).map_err(|e| e.to_string())?;
            if esp_http_client_fetch_headers(self.client) < 0 {
                return Err("no answer".into());
            }
            self.head.status = esp_http_client_get_status_code(self.client) as u16;
        }
        if self.head.status == 206 && self.head.edition == edition { Ok(()) } else { Err(format!("answer {}", self.head.status)) }
    }
    /// All of what was asked for, if it is `n` bytes.
    pub fn all(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        velo_core::memory::exactly(&mut out, n).map_err(|_| "there is not enough memory")?;
        loop {
            match self.read()? {
                [] => return if out.len() == n { Ok(out) } else { Err("no complete answer".into()) },
                d if out.len() + d.len() > n => return Err("more than was asked for".into()),
                d => out.extend_from_slice(d),
            }
        }
    }

    /// What has arrived since; nothing at the end.
    pub fn read(&mut self) -> Result<&[u8], String> {
        // SAFETY: the library writes at most the given length into `buf`.
        unsafe {
            match esp_http_client_read(self.client, self.buf.as_mut_ptr() as *mut _, self.buf.len() as i32) {
                n if n > 0 => Ok(&self.buf[..n as usize]),
                0 if esp_http_client_is_complete_data_received(self.client) => Ok(&[]),
                _ => Err("the connection broke".into()),
            }
        }
    }

    /// Several servers may have the same name. The next connection asks again which ones there are.
    pub fn other_server() {
        // SAFETY: runs the function where the network's own data may be changed.
        unsafe { esp_netif_tcpip_exec(Some(forget_addresses), std::ptr::null_mut()) };
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: released once; `head` is dropped after this.
        unsafe { esp_http_client_cleanup(self.client) };
    }
}
