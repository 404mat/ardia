use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crypto::{Backend, Crypto, CryptoError, DIGEST_BYTES, KEY_BYTES, NONCE_BYTES};
use zeroize::Zeroizing;

const PREFIX: &[u8] = b"prefix";
const PLAINTEXT: &[u8] = b"SECRET_PLAINTEXT";

struct WipeCheckingAllocator;

static WATCHED: AtomicUsize = AtomicUsize::new(0);
static LEAKED: AtomicBool = AtomicBool::new(false);

unsafe impl GlobalAlloc for WipeCheckingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if !block.is_null()
            && layout.size() >= PREFIX.len() + PLAINTEXT.len()
            && WATCHED
                .compare_exchange(block as usize, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let plain =
                unsafe { std::slice::from_raw_parts(block.add(PREFIX.len()), PLAINTEXT.len()) };
            LEAKED.store(plain.iter().any(|&byte| byte != 0), Ordering::Release);
        }
        unsafe { System.dealloc(block, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: WipeCheckingAllocator = WipeCheckingAllocator;

struct DefaultInPlace;

impl Crypto for DefaultInPlace {
    fn sha256(_: &[u8]) -> [u8; DIGEST_BYTES] {
        unreachable!()
    }

    fn hmac_sha256(_: &[u8], _: &[&[u8]]) -> [u8; DIGEST_BYTES] {
        unreachable!()
    }

    fn hkdf_sha256(_: &[u8], _: &[u8], _: &[u8], _: &mut [u8]) -> Result<(), CryptoError> {
        unreachable!()
    }

    fn aes256gcm_seal(
        key: &[u8; KEY_BYTES],
        nonce: &[u8; NONCE_BYTES],
        aad: &[u8],
        plain: &[u8],
    ) -> Result<Vec<u8>, CryptoError> {
        Backend::aes256gcm_seal(key, nonce, aad, plain)
    }

    fn aes256gcm_open(
        _: &[u8; KEY_BYTES],
        _: &[u8; NONCE_BYTES],
        _: &[u8],
        _: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        unreachable!()
    }

    fn fill_random(_: &mut [u8]) -> Result<(), CryptoError> {
        unreachable!()
    }

    #[cfg(feature = "ed25519")]
    fn ed25519_verify(_: &[u8; 32], _: &[u8], _: &[u8; 64]) -> bool {
        unreachable!()
    }
}

#[test]
fn default_seal_in_place_wipes_plaintext_before_reallocation() {
    let key = [0x11u8; KEY_BYTES];
    let nonce = [0x22u8; NONCE_BYTES];
    let mut buffer = [PREFIX, PLAINTEXT].concat();
    assert_eq!(buffer.capacity(), PREFIX.len() + PLAINTEXT.len());

    WATCHED.store(buffer.as_ptr() as usize, Ordering::Release);
    DefaultInPlace::aes256gcm_seal_in_place(&key, &nonce, b"", &mut buffer, PREFIX.len()).unwrap();

    assert_eq!(WATCHED.load(Ordering::Acquire), 0);
    assert!(!LEAKED.load(Ordering::Acquire));
    assert_eq!(&buffer[..PREFIX.len()], PREFIX);
    assert_eq!(
        Backend::aes256gcm_open(&key, &nonce, b"", &buffer[PREFIX.len()..])
            .unwrap()
            .as_slice(),
        PLAINTEXT
    );
}
