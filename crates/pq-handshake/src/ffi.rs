//! C interface. `include/pq_handshake.h` documents ownership and lifetimes.
//!
//! Every state type consists of `u8` and `u32` fields only, so any initialized
//! memory of the right size and alignment is a valid value.
#![allow(clippy::missing_safety_doc)]

use crate::*;

pub const OK: i32 = 0;

// The header repeats these sizes.
const _: () = {
    assert!(size_of::<Identity>() == 64);
    assert!(size_of::<Peer>() == 96);
    assert!(size_of::<Session>() == 72);
    assert!(size_of::<Initiator>() == 200);
    assert!(size_of::<Responder>() == 1384);
    assert!(align_of::<Initiator>() == 4 && align_of::<Responder>() == 4);
};

#[repr(C)]
#[derive(Default)]
pub struct pqh_header {
    pub kind: u32,
    pub retry: u32,
    pub sender: u32,
    pub receiver: u32,
}

/// Safety: `pointer` is null or valid for reads of `T` for the call.
unsafe fn input<'a, T>(pointer: *const T) -> Result<&'a T, Error> {
    if !pointer.is_aligned() {
        return Err(Error::Argument);
    }
    unsafe { pointer.as_ref() }.ok_or(Error::Argument)
}

/// Safety: `pointer` is null or valid for exclusive access to `T` for the call.
unsafe fn output<'a, T>(pointer: *mut T) -> Result<&'a mut T, Error> {
    if !pointer.is_aligned() {
        return Err(Error::Argument);
    }
    unsafe { pointer.as_mut() }.ok_or(Error::Argument)
}

/// Safety: `pointer` is null or valid for reads of `len` bytes for the call.
unsafe fn bytes<'a>(pointer: *const u8, len: usize) -> Result<&'a [u8], Error> {
    if pointer.is_null() || len > isize::MAX as usize {
        return Err(Error::Argument);
    }
    Ok(unsafe { core::slice::from_raw_parts(pointer, len) })
}

fn code(result: Result<(), Error>) -> i32 {
    match result {
        Ok(()) => OK,
        Err(error) => error as i32,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_wipe(memory: *mut u8, len: usize) {
    if !memory.is_null() && len <= isize::MAX as usize {
        unsafe { core::slice::from_raw_parts_mut(memory, len) }.zeroize();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_inspect(
    message: *const u8,
    len: usize,
    header: *mut pqh_header,
) -> i32 {
    code((|| {
        let found = inspect(unsafe { bytes(message, len) }?)?;
        *unsafe { output(header) }? = pqh_header {
            kind: found.kind as u32,
            retry: found.retry.into(),
            sender: found.sender,
            receiver: found.receiver,
        };
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_identity_init(
    identity: *mut Identity,
    private_key: *const [u8; 32],
    public_key: *mut [u8; 32],
) -> i32 {
    code((|| {
        let identity = unsafe { output(identity) }?;
        identity.init(unsafe { input(private_key) }?);
        if !public_key.is_null() {
            *unsafe { output(public_key) }? = identity.public;
        }
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_peer_init(
    peer: *mut Peer,
    identity: *const Identity,
    public_key: *const [u8; 32],
    psk: *const [u8; 32],
) -> i32 {
    code((|| {
        let psk = if psk.is_null() {
            &[0; 32]
        } else {
            unsafe { input(psk) }?
        };
        unsafe { output(peer)?.init(input(identity)?, input(public_key)?, psk) }
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_initiator_start(
    initiator: *mut Initiator,
    identity: *const Identity,
    peer: *const Peer,
    local_index: u32,
    timestamp: *const [u8; 12],
    retry: u32,
    random: *mut [u8; INITIATION_RANDOM_LEN],
    message: *mut [u8; INITIATION_LEN],
) -> i32 {
    code((|| unsafe {
        output(initiator)?.start(
            input(identity)?,
            input(peer)?,
            local_index,
            input(timestamp)?,
            retry != 0,
            output(random)?,
            output(message)?,
        )
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_initiator_finish(
    initiator: *mut Initiator,
    identity: *const Identity,
    message: *const u8,
    len: usize,
    session: *mut Session,
) -> i32 {
    code((|| unsafe {
        output(initiator)?.finish(input(identity)?, bytes(message, len)?, output(session)?)
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_responder_receive(
    responder: *mut Responder,
    identity: *const Identity,
    message: *const u8,
    len: usize,
    peer_public_key: *mut [u8; 32],
) -> i32 {
    code((|| unsafe {
        let public = output(peer_public_key)?;
        *public = output(responder)?.receive(input(identity)?, bytes(message, len)?)?;
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_responder_authenticate(
    responder: *mut Responder,
    peer: *const Peer,
    timestamp: *mut [u8; 12],
) -> i32 {
    code((|| unsafe {
        let timestamp = output(timestamp)?;
        *timestamp = output(responder)?.authenticate(input(peer)?)?;
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_responder_respond(
    responder: *mut Responder,
    local_index: u32,
    random: *mut [u8; RESPONSE_RANDOM_LEN],
    message: *mut [u8; RESPONSE_LEN],
    session: *mut Session,
) -> i32 {
    code((|| unsafe {
        output(responder)?.respond(
            local_index,
            output(random)?,
            output(message)?,
            output(session)?,
        )
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_open_cookie_reply(
    peer: *const Peer,
    mac1: *const [u8; 16],
    reply: *const u8,
    len: usize,
    cookie: *mut [u8; 16],
) -> i32 {
    code((|| unsafe {
        let cookie = output(cookie)?;
        *cookie = open_cookie_reply(input(peer)?, input(mac1)?, bytes(reply, len)?)?;
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_write_mac2(
    message: *mut u8,
    len: usize,
    cookie: *const [u8; 16],
) -> i32 {
    code((|| {
        if message.is_null() || len > isize::MAX as usize {
            return Err(Error::Argument);
        }
        let message = unsafe { core::slice::from_raw_parts_mut(message, len) };
        write_mac2(message, unsafe { input(cookie) }?)
    })())
}

/// Returns 1 if MAC2 is valid, 0 if not and a negative error code otherwise.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pqh_verify_mac2(
    message: *const u8,
    len: usize,
    cookie: *const [u8; 16],
) -> i32 {
    match (|| unsafe { verify_mac2(bytes(message, len)?, input(cookie)?) })() {
        Ok(valid) => valid.into(),
        Err(error) => error as i32,
    }
}

#[cfg(feature = "panic-abort")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe extern "C" {
        fn abort() -> !;
    }
    unsafe { abort() }
}
