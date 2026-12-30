//! Thin wrappers around the RustCrypto and dalek crates. No primitives here.

use blake2::{
    Blake2s256, Blake2sMac, Digest,
    digest::{KeyInit, Mac, consts::U16},
};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, Tag, XChaCha20Poly1305, XNonce, aead::AeadInOut};
use hkdf::SimpleHkdf;
use x25519_dalek::{PublicKey, SharedSecret, StaticSecret};
use zeroize::Zeroizing;

use crate::Error;

pub(crate) type Secret = Zeroizing<[u8; 32]>;

pub(crate) const TAG: usize = 16;

pub(crate) fn hash(first: &[u8], second: &[u8]) -> [u8; 32] {
    Blake2s256::new()
        .chain_update(first)
        .chain_update(second)
        .finalize()
        .into()
}

fn keyed_mac(key: &[u8], data: &[u8]) -> Blake2sMac<U16> {
    let mut mac =
        <Blake2sMac<U16> as KeyInit>::new_from_slice(key).expect("16 and 32 byte keys are valid");
    Mac::update(&mut mac, data);
    mac
}

pub(crate) fn mac(key: &[u8], data: &[u8]) -> [u8; 16] {
    keyed_mac(key, data).finalize().into_bytes().into()
}

/// Constant-time comparison.
pub(crate) fn mac_matches(key: &[u8], data: &[u8], expected: &[u8]) -> bool {
    keyed_mac(key, data).verify_slice(expected).is_ok()
}

/// WireGuard's KDF1, KDF2 and KDF3 are HKDF with an empty info string.
#[inline(never)]
pub(crate) fn kdf<const N: usize>(
    chain: &[u8; 32],
    input: &[u8],
    output: &mut Zeroizing<[[u8; 32]; N]>,
) {
    SimpleHkdf::<Blake2s256>::new(Some(chain), input)
        .expand(&[], output.as_flattened_mut())
        .expect("at most 96 bytes are requested");
}

fn counter_nonce(counter: u8) -> Nonce {
    let mut nonce = Nonce::default();
    nonce[4] = counter;
    nonce
}

/// Encrypts `buffer[..len - 16]` in place and writes the tag to the last 16 bytes.
#[inline(never)]
pub(crate) fn seal(key: &Secret, counter: u8, aad: &[u8; 32], buffer: &mut [u8]) {
    let (text, tag) = buffer.split_at_mut(buffer.len() - TAG);
    let computed = ChaCha20Poly1305::new((&**key).into())
        .encrypt_inout_detached(&counter_nonce(counter), aad, text.into())
        .expect("handshake fields are short");
    tag.copy_from_slice(&computed);
}

/// Decrypts `sealed` into `output`, which must be 16 bytes shorter.
#[inline(never)]
pub(crate) fn open(
    key: &Secret,
    counter: u8,
    aad: &[u8; 32],
    sealed: &[u8],
    output: &mut [u8],
) -> Result<(), Error> {
    let (text, tag) = sealed.split_at(sealed.len() - TAG);
    let tag = Tag::try_from(tag).map_err(|_| Error::Length)?;
    output.copy_from_slice(text);
    ChaCha20Poly1305::new((&**key).into())
        .decrypt_inout_detached(&counter_nonce(counter), aad, output.into(), &tag)
        .map_err(|_| Error::Authentication)
}

#[inline(never)]
pub(crate) fn open_extended(
    key: &[u8; 32],
    nonce: &[u8; 24],
    aad: &[u8],
    sealed: &[u8; 32],
) -> Result<[u8; 16], Error> {
    let (text, tag) = sealed.split_at(TAG);
    let tag = Tag::try_from(tag).map_err(|_| Error::Length)?;
    let mut output = [0; 16];
    output.copy_from_slice(text);
    XChaCha20Poly1305::new(key.into())
        .decrypt_inout_detached(
            &XNonce::from(*nonce),
            aad,
            output.as_mut_slice().into(),
            &tag,
        )
        .map_err(|_| Error::Authentication)?;
    Ok(output)
}

#[inline(never)]
pub(crate) fn public_key(private: &[u8; 32]) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(*private)).to_bytes()
}

/// Rejects the all-zero result that low-order points give, as wireguard-go does.
#[inline(never)]
pub(crate) fn dh(private: &[u8; 32], public: &[u8; 32]) -> Result<SharedSecret, Error> {
    let shared = StaticSecret::from(*private).diffie_hellman(&PublicKey::from(*public));
    if shared.was_contributory() {
        Ok(shared)
    } else {
        Err(Error::InvalidKey)
    }
}

/// ML-KEM-768 from mlkem-native, which is C code behind a Rust interface. It
/// was chosen over the ml-kem crate because it needs about half the stack.
pub(crate) mod kem {
    use mlkem_native::mlkem768::{
        Ciphertext, PublicKey, SecretKey, SharedSecret, decapsulate as native_decapsulate,
        encapsulate_derand, keypair_derand, validate_public_key,
    };

    use super::*;

    pub(crate) const SEED: usize = 64;
    pub(crate) const PUBLIC: usize = 1184;
    pub(crate) const CIPHERTEXT: usize = 1088;

    /// Key generation cannot fail: errors exist only for optional features of
    /// the C code that this build does not use.
    const INFALLIBLE: &str = "key generation without a self-test cannot fail";

    #[inline(never)]
    fn secret_key(seed: &[u8; SEED], secret: &mut SecretKey) {
        let mut public = PublicKey::uninit();
        keypair_derand(seed, &mut public, secret).expect(INFALLIBLE);
    }

    #[inline(never)]
    pub(crate) fn write_public_key(seed: &[u8; SEED], output: &mut [u8; PUBLIC]) {
        let (mut public, mut secret) = (PublicKey::uninit(), SecretKey::uninit());
        keypair_derand(seed, &mut public, &mut secret).expect(INFALLIBLE);
        public.export(output);
    }

    fn import(public: &[u8; PUBLIC]) -> Result<PublicKey, Error> {
        let mut key = PublicKey::uninit();
        key.import(public).map_err(|_| Error::Length)?;
        Ok(key)
    }

    /// FIPS 203 modulus check.
    #[inline(never)]
    pub(crate) fn check_public_key(public: &[u8; PUBLIC]) -> Result<(), Error> {
        validate_public_key(&import(public)?).map_err(|_| Error::InvalidKey)
    }

    #[inline(never)]
    pub(crate) fn encapsulate(
        public: &[u8; PUBLIC],
        random: &[u8; 32],
        output: &mut [u8],
    ) -> Result<Secret, Error> {
        let (mut ciphertext, mut shared) = (Ciphertext::uninit(), SharedSecret::uninit());
        encapsulate_derand(&import(public)?, random, &mut ciphertext, &mut shared)
            .map_err(|_| Error::InvalidKey)?;
        output.copy_from_slice(ciphertext.as_bytes());
        Ok(Zeroizing::new(*shared.as_bytes()))
    }

    #[inline(never)]
    pub(crate) fn decapsulate(
        seed: &[u8; SEED],
        ciphertext: &[u8; CIPHERTEXT],
    ) -> Result<Secret, Error> {
        let (mut secret, mut shared) = (SecretKey::uninit(), SharedSecret::uninit());
        secret_key(seed, &mut secret);
        native_decapsulate(&secret, &Ciphertext::from_bytes(*ciphertext), &mut shared)
            .map_err(|_| Error::InvalidKey)?;
        Ok(Zeroizing::new(*shared.as_bytes()))
    }
}

/// Stack used below each public function: the last three run ML-KEM. Measured on
/// riscv32imc at opt-level s with `riscv/measure.py`, which also searches the
/// stack for remaining secrets. Repeat it after a toolchain or dependency update.
pub(crate) const KEY_STACK: usize = 3 * 1024; // identity, peer and receive
pub(crate) const AUTHENTICATE_STACK: usize = 4 * 1024;
pub(crate) const START_STACK: usize = 16 * 1024;
pub(crate) const RESPOND_STACK: usize = 18 * 1024;
pub(crate) const FINISH_STACK: usize = 25 * 1024;

/// Overwrites the stack area that earlier calls used.
///
/// The hmac crate leaves key material in dead stack frames. This is
/// best effort: it relies on being called from the same depth as those calls,
/// and registers are not cleared.
#[inline(never)]
pub(crate) fn wipe_stack<const N: usize>() {
    use core::mem::MaybeUninit;
    use zeroize::Zeroize;
    [MaybeUninit::<u8>::uninit(); N].as_mut_slice().zeroize();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kem_modulus_check() {
        let mut public = [0; kem::PUBLIC];
        kem::write_public_key(&[7; kem::SEED], &mut public);
        assert_eq!(kem::check_public_key(&public), Ok(()));
        // First 12-bit coefficient: 3328 is the largest valid value.
        (public[0], public[1]) = (0x00, (public[1] & 0xf0) | 0x0d);
        assert_eq!(kem::check_public_key(&public), Ok(()));
        public[0] = 0x01;
        assert_eq!(kem::check_public_key(&public), Err(Error::InvalidKey));
        assert_eq!(
            kem::check_public_key(&[0xff; kem::PUBLIC]),
            Err(Error::InvalidKey)
        );
    }

    /// Changed ciphertexts give an unrelated secret rather than an error.
    #[test]
    fn kem_implicit_rejection() {
        let (mut public, mut ciphertext) = ([0; kem::PUBLIC], [0; kem::CIPHERTEXT]);
        kem::write_public_key(&[7; kem::SEED], &mut public);
        let sent = kem::encapsulate(&public, &[9; 32], &mut ciphertext).unwrap();
        assert_eq!(
            *kem::decapsulate(&[7; kem::SEED], &ciphertext).unwrap(),
            *sent
        );
        ciphertext[0] ^= 1;
        assert_ne!(
            *kem::decapsulate(&[7; kem::SEED], &ciphertext).unwrap(),
            *sent
        );
    }
}
