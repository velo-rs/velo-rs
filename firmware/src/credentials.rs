//! The key is on the storage chip. Only a nonce, authentication tag and ciphertext go into app flash.
use esp_idf_svc::sys::*;
use velo_core::bytes::{put_string, Reader};
use velo_core::net::Secret;
use velo_core::phone::Known;

/// What is sealed. It is part of the seal, so that one is never taken for the other.
#[derive(Clone, Copy)]
enum What {
    Wifi,
    Phone,
}
impl What {
    fn label(self) -> &'static [u8] {
        match self {
            What::Wifi => b"velo-rs Wi-Fi 1",
            What::Phone => b"velo-rs phone 1",
        }
    }
}
const NONCE: usize = 12;
const TAG: usize = 16;

pub struct Credentials {
    key: [u8; 32],
    nonce: [u8; NONCE],
}

impl Credentials {
    /// Once at startup, before either radio or the ADC is in use.
    pub fn start(library: &library::Library) -> Option<Self> {
        let mut fresh = [0; 32];
        let mut nonce = [0; NONCE];
        // SAFETY: the hardware entropy source is enabled only around these two bounded writes.
        // The emulator has no ADC and handles synthetic settings only.
        unsafe {
            #[cfg(not(feature = "emulator"))]
            bootloader_random_enable();
            esp_fill_random(fresh.as_mut_ptr().cast(), fresh.len());
            esp_fill_random(nonce.as_mut_ptr().cast(), nonce.len());
            #[cfg(not(feature = "emulator"))]
            bootloader_random_disable();
        }
        let key = library.wifi_key(&fresh).ok();
        wipe(&mut fresh);
        Some(Self { key: key?, nonce })
    }

    /// For the key of the web page: see tls.rs.
    pub fn secret(&self) -> [u8; 32] {
        self.key
    }

    fn with_key(&self, run: impl FnOnce(*mut mbedtls_chachapoly_context) -> i32) -> bool {
        let mut ctx = mbedtls_chachapoly_context::default();
        // SAFETY: a live context, initialized and cleared here, and a 32-byte key.
        unsafe {
            mbedtls_chachapoly_init(&mut ctx);
            let ok = mbedtls_chachapoly_setkey(&mut ctx, self.key.as_ptr()) == 0 && run(&mut ctx) == 0;
            mbedtls_chachapoly_free(&mut ctx);
            ok
        }
    }

    pub fn seal_network(&mut self, name: &str, password: &Secret) -> Option<Vec<u8>> {
        let mut plain = Vec::with_capacity(name.len() + password.0.len() + 10);
        put_string(&mut plain, name);
        put_string(&mut plain, &password.0);
        self.seal(What::Wifi, plain)
    }
    pub fn open_network(&self, sealed: &[u8]) -> Option<(String, Secret)> {
        self.open(What::Wifi, sealed, |plain| {
            let mut r = Reader::new(plain);
            let (name, pass) = (r.string()?, r.string()?);
            (r.is_empty() && !name.is_empty()).then(|| (name.into(), Secret(pass.into())))
        })
    }
    pub fn seal_phone(&mut self, k: &Known) -> Option<Vec<u8>> {
        self.seal(What::Phone, k.encode())
    }
    pub fn open_phone(&self, sealed: &[u8]) -> Option<Known> {
        self.open(What::Phone, sealed, Known::decode)
    }

    fn seal(&mut self, what: What, mut plain: Vec<u8>) -> Option<Vec<u8>> {
        // Start at a fresh random 96-bit nonce each boot, then count even if a save fails.
        for b in &mut self.nonce {
            *b = b.wrapping_add(1);
            if *b != 0 { break; }
        }
        let label = what.label();
        let mut sealed = vec![0; NONCE + TAG + plain.len()];
        sealed[..NONCE].copy_from_slice(&self.nonce);
        let (tag, cipher) = sealed[NONCE..].split_at_mut(TAG);
        // SAFETY: the nonce and tag have their fixed sizes and both data buffers have plain.len() bytes.
        let ok = self.with_key(|ctx| unsafe {
            mbedtls_chachapoly_encrypt_and_tag(ctx, plain.len(), self.nonce.as_ptr(), label.as_ptr(), label.len(),
                plain.as_ptr(), cipher.as_mut_ptr(), tag.as_mut_ptr())
        });
        wipe(&mut plain);
        ok.then_some(sealed)
    }

    fn open<T>(&self, what: What, sealed: &[u8], read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        let (nonce, rest) = sealed.split_at_checked(NONCE)?;
        let (tag, cipher) = rest.split_at_checked(TAG)?;
        if cipher.is_empty() { return None; }
        let mut plain = vec![0; cipher.len()];
        let label = what.label();
        // SAFETY: lengths checked above. No decrypted bytes are used unless the tag verifies.
        let ok = self.with_key(|ctx| unsafe {
            mbedtls_chachapoly_auth_decrypt(ctx, cipher.len(), nonce.as_ptr(), label.as_ptr(), label.len(),
                tag.as_ptr(), cipher.as_ptr(), plain.as_mut_ptr())
        });
        let result = if ok { read(&plain) } else { None };
        wipe(&mut plain);
        result
    }
}

fn wipe(bytes: &mut [u8]) {
    // SAFETY: this slice is writable for exactly this many bytes.
    unsafe { mbedtls_platform_zeroize(bytes.as_mut_ptr().cast(), bytes.len()) };
}

#[cfg(feature = "emulator")]
pub fn trial() {
    let mut keys = Credentials { key: [7; 32], nonce: [3; NONCE] };
    let secret = Secret("test credential".into());
    let mut sealed = keys.seal_network("Test", &secret).unwrap();
    assert!(!sealed.windows(secret.0.len()).any(|s| s == secret.0.as_bytes()));
    assert!(keys.open_network(&sealed) == Some(("Test".into(), secret.clone())));
    assert!(keys.seal_network("Test", &secret).unwrap() != sealed);
    let phone = velo_core::iphone::Pretend::known();
    let other = keys.seal_phone(&phone).unwrap();
    assert!(!other.windows(8).any(|w| w == &phone.bond.key[..8] || w == b"WhatsApp"));
    assert!(keys.open_phone(&other) == Some(phone) && keys.open_network(&other).is_none() && keys.open_phone(&sealed).is_none());
    for i in [0, NONCE, NONCE + TAG] {
        sealed[i] ^= 1;
        assert!(keys.open_network(&sealed).is_none());
        sealed[i] ^= 1;
    }
    keys.key[0] ^= 1;
    assert!(keys.open_network(&sealed).is_none() && keys.open_phone(&other).is_none());
    log!("sealing checked");
}
