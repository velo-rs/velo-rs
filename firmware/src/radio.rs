//! Wi-Fi as a client. The driver keeps no data of its own in flash: it is started without the settings
//! area it usually uses, because that one is shared with the stock firmware.
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::sys::*;
use esp_idf_svc::wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi, WifiEvent};
use crate::tiles::clock;
use std::sync::atomic::{AtomicU16, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use velo_core::net::{Network, Secret, REFUSED};

/// How often joining is tried in a row, and how long each try may take.
const TRIES: u32 = 3;
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Radio {
    sysloop: EspSystemEventLoop,
    wifi: Option<BlockingWifi<EspWifi<'static>>>,
}

impl Radio {
    pub fn new(sysloop: EspSystemEventLoop) -> Self {
        Self { sysloop, wifi: None }
    }

    fn on(&mut self) -> Result<&mut BlockingWifi<EspWifi<'static>>, EspError> {
        if self.wifi.is_none() {
            // SAFETY: this is the only user of the radio, and `off` drops the driver before it is taken again.
            let modem = unsafe { Modem::steal() };
            let mut w = BlockingWifi::wrap(EspWifi::new(modem, self.sysloop.clone(), None)?, self.sysloop.clone())?;
            w.set_configuration(&Configuration::Client(ClientConfiguration::default()))?;
            w.start()?;
            self.wifi = Some(w);
        }
        Ok(self.wifi.as_mut().expect("just made"))
    }

    pub fn scan(&mut self) -> Result<Vec<Network>, String> {
        let w = self.on().map_err(|e| e.to_string())?;
        let mut found = w.scan().map_err(|e| e.to_string())?;
        found.sort_by_key(|a| -(a.signal_strength as i32));
        let mut out: Vec<Network> = Vec::new();
        for a in found {
            // One entry per name: a house often has several stations.
            if a.ssid.is_empty() || out.iter().any(|n| n.name == a.ssid.as_str()) || out.len() == 12 {
                continue;
            }
            let bars = match a.signal_strength {
                -60.. => 4,
                -70.. => 3,
                -80.. => 2,
                _ => 1,
            };
            out.push(Network { name: a.ssid.as_str().into(), bars, locked: a.auth_method != Some(AuthMethod::None) });
        }
        Ok(out)
    }

    /// Joins and waits for an address, which it returns. Several tries: after a crash the router still holds the
    /// connection from before and refuses, and in a busy place one message of the many gets lost.
    #[allow(non_upper_case_globals)]
    pub fn join(&mut self, name: &str, secret: &Secret) -> Result<String, String> {
        let odd = |_| "The name or password is too long".to_string();
        let conf = ClientConfiguration {
            ssid: name.try_into().map_err(odd)?,
            password: secret.0.as_str().try_into().map_err(odd)?,
            // The least that is accepted. With a password, an open network of the same name is refused.
            auth_method: if secret.0.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
            ..Default::default()
        };
        let sysloop = self.sysloop.clone();
        let w = self.on().map_err(|e| e.to_string())?;
        let _ = w.disconnect();
        w.set_configuration(&Configuration::Client(conf)).map_err(|e| e.to_string())?;
        // The library only says that it took too long. The driver knows why, and at once.
        let why = Arc::new(AtomicU16::new(0));
        let said = why.clone();
        let _ears = sysloop
            .subscribe::<WifiEvent, _>(move |e| {
                if let WifiEvent::StaDisconnected(d) = e {
                    // Leaving by our own wish is not a reason.
                    if !matches!(d.reason() as u32, wifi_err_reason_t_WIFI_REASON_ASSOC_LEAVE | wifi_err_reason_t_WIFI_REASON_AUTH_LEAVE) {
                        said.store(d.reason(), SeqCst);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let mut refused = 0;
        let mut problem = "";
        for n in 1..=TRIES {
            if n > 1 {
                let _ = w.disconnect();
                std::thread::sleep(Duration::from_millis(500 * n as u64));
            }
            why.store(0, SeqCst);
            let start = clock();
            let tried = w.wifi_mut().connect().and_then(|_| w.wifi_wait_while(|| Ok(!w.is_connected()? && why.load(SeqCst) == 0), Some(PATIENCE)));
            if tried.is_ok() && w.is_connected().unwrap_or(false) {
                if w.wait_netif_up().is_ok() {
                    let ip = w.wifi().sta_netif().get_ip_info().map_err(|e| e.to_string())?.ip;
                    if n > 1 {
                        log!("wifi: try {n} worked");
                    }
                    return Ok(ip.to_string());
                }
                problem = "The network gave no address";
            } else {
                problem = match why.load(SeqCst) as u32 {
                    wifi_err_reason_t_WIFI_REASON_4WAY_HANDSHAKE_TIMEOUT
                    | wifi_err_reason_t_WIFI_REASON_HANDSHAKE_TIMEOUT
                    | wifi_err_reason_t_WIFI_REASON_MIC_FAILURE
                    | wifi_err_reason_t_WIFI_REASON_AUTH_FAIL => {
                        refused += 1;
                        "The router refuses"
                    }
                    wifi_err_reason_t_WIFI_REASON_NO_AP_FOUND
                    | wifi_err_reason_t_WIFI_REASON_NO_AP_FOUND_W_COMPATIBLE_SECURITY
                    | wifi_err_reason_t_WIFI_REASON_NO_AP_FOUND_IN_AUTHMODE_THRESHOLD
                    | wifi_err_reason_t_WIFI_REASON_NO_AP_FOUND_IN_RSSI_THRESHOLD => "The network is out of reach",
                    _ => "The router does not answer",
                };
            }
            log!("wifi: try {n} failed after {} ms: {problem} (reason {})", (clock() - start) / 1000, why.load(SeqCst));
        }
        let _ = w.disconnect();
        // One refusal can be bad luck. Every time is the password.
        Err(if refused == TRIES && !secret.0.is_empty() { REFUSED } else { problem }.into())
    }

    pub fn is_on(&self) -> bool {
        self.wifi.is_some()
    }
    pub fn connected(&self) -> bool {
        self.wifi.as_ref().is_some_and(|w| w.is_connected().unwrap_or(false))
    }
    pub fn off(&mut self) {
        if let Some(mut w) = self.wifi.take() {
            let _ = w.stop();
        }
    }
}

/// The radio usually sleeps between two beacons, which makes every answer up to a tenth of a second late.
pub fn awake(on: bool) {
    // SAFETY: a setting. Without Wi-Fi the driver refuses it, and it starts with the pauses.
    unsafe { esp_wifi_set_ps(if on { wifi_ps_type_t_WIFI_PS_NONE } else { wifi_ps_type_t_WIFI_PS_MIN_MODEM }) };
}
