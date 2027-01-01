//! What the page calls. It writes its input to [`input`], calls one function and reads as
//! many bytes from [`output`] as the function returned. Both buffers are wiped by the
//! next call.
use std::cell::RefCell;

use crate::installer::Installer;
use crate::secret::Secret;

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

struct State {
    installer: Installer,
    input: Secret,
    output: Secret,
    /// The frames that answer what the board said.
    frames: Secret,
}

impl Default for State {
    fn default() -> Self {
        let empty = || Secret::new(Vec::new());
        Self {
            installer: Installer::default(),
            input: empty(),
            output: empty(),
            frames: empty(),
        }
    }
}

/// Takes the input and keeps the answer.
fn answer(f: impl FnOnce(&mut Installer, Secret) -> Vec<u8>) -> usize {
    STATE.with_borrow_mut(|state| {
        let input = std::mem::replace(&mut state.input, Secret::new(Vec::new()));
        state.output = Secret::new(f(&mut state.installer, input));
        state.output.len()
    })
}

#[unsafe(no_mangle)]
extern "C" fn input(len: usize) -> *mut u8 {
    STATE.with_borrow_mut(|state| {
        state.input = Secret::new(vec![0; len]);
        state.input.bytes_mut().as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn output() -> *const u8 {
    STATE.with_borrow(|state| state.output.bytes().as_ptr())
}

#[unsafe(no_mangle)]
extern "C" fn services() -> usize {
    answer(|i, _| i.services().into())
}

/// The input is the bootloader, the partition table and the image.
#[unsafe(no_mangle)]
extern "C" fn release(bootloader: usize, table: usize) -> usize {
    answer(|i, input| {
        let parts = input.bytes().split_at_checked(bootloader);
        let parts = parts.and_then(|(b, rest)| Some((b, rest.split_at_checked(table)?)));
        let Some((bootloader, (table, image))) = parts else {
            return b"error damaged\n".into();
        };
        i.release(bootloader, table, image).into()
    })
}

/// The input is the first part of the flash and one byte for each block.
#[unsafe(no_mangle)]
extern "C" fn examine(flash: u32, head: usize) -> usize {
    answer(|i, mut input| {
        let blocks = input.bytes().get(head..).unwrap_or_default();
        let used = blocks.iter().map(|&b| b != 0).collect();
        input.truncate(head);
        i.examine(flash, input, used).into()
    })
}

#[unsafe(no_mangle)]
extern "C" fn application(offset: u32) -> usize {
    answer(|i, input| i.application(offset, input.bytes()).into())
}

#[unsafe(no_mangle)]
extern "C" fn settings(release: usize) -> usize {
    answer(|i, _| i.settings(release).into())
}

#[unsafe(no_mangle)]
extern "C" fn plan(release: usize, erase: u32) -> usize {
    answer(|i, _| i.plan(release, erase != 0).into())
}

#[unsafe(no_mangle)]
extern "C" fn step(number: usize) -> usize {
    answer(|i, _| i.step(number).into())
}

#[unsafe(no_mangle)]
extern "C" fn data(number: usize) -> usize {
    answer(|i, _| i.data(number).into())
}

#[unsafe(no_mangle)]
extern "C" fn after(done: usize) -> usize {
    answer(|i, _| i.after(done).into())
}

#[unsafe(no_mangle)]
extern "C" fn tunnel() -> usize {
    answer(|i, input| i.tunnel(input.bytes()).into())
}

#[unsafe(no_mangle)]
extern "C" fn forget_tunnel() -> usize {
    answer(|i, _| {
        i.forget_tunnel();
        Vec::new()
    })
}

/// The input is the name of the network and its passphrase.
#[unsafe(no_mangle)]
extern "C" fn talk(release: usize, name: usize) -> usize {
    answer(|i, input| match input.bytes().split_at_checked(name) {
        Some((name, passphrase)) => i.talk(release, name, passphrase).into(),
        None => b"error network\n".into(),
    })
}

#[unsafe(no_mangle)]
extern "C" fn reopened() -> usize {
    answer(|i, _| {
        i.reopened();
        Vec::new()
    })
}

#[unsafe(no_mangle)]
extern "C" fn heard() -> usize {
    let mut frames = Secret::new(Vec::new());
    let len = answer(|i, input| {
        let (reports, answer) = i.heard(input.bytes());
        frames = answer;
        reports.into()
    });
    STATE.with_borrow_mut(|state| state.frames = frames);
    len
}

/// Moves the frames of the last [`heard`] to the output.
#[unsafe(no_mangle)]
extern "C" fn frames() -> usize {
    STATE.with_borrow_mut(|state| {
        state.output = std::mem::replace(&mut state.frames, Secret::new(Vec::new()));
        state.output.len()
    })
}
