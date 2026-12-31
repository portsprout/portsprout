//! Carries out what the state machine asks for, on a thread of its own.
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::device::{Device, Fault, Port, Stream};
use crate::files;
use crate::flash::{Area, BLOCK, Board, DESCRIPTOR_END, HEAD, Plan, SCAN};
use crate::link::{Decoder, Network, Provisioning, Report};
use crate::secret::Secret;

#[derive(Debug)]
pub enum Task {
    /// Report boards, except the one that is finished, until the next task.
    Wait {
        finished: Option<Port>,
    },
    Open(Port),
    /// Copy this many bytes to a new file.
    Backup {
        path: PathBuf,
        size: u32,
    },
    Write(Plan),
    /// Connect again to the board with this address first.
    Rewrite {
        plan: Plan,
        port: Port,
        mac: String,
    },
    /// Start the program and report what it says until the next task.
    Start {
        port: Port,
        greeting: &'static str,
        network: Option<Network>,
    },
    /// Start the program that is on the board, and end.
    Leave,
}

#[derive(Debug)]
pub enum News {
    Ports(Vec<Port>),
    Opened(Result<Board, Fault>),
    /// Bytes in the backup so far.
    Saved(u32),
    BackedUp(Result<(), Fault>),
    /// Steps of the plan that are done.
    Written(usize),
    Finished(Result<(), Fault>),
    Heard(Report),
    /// The port is gone.
    Unplugged,
    /// A technical detail without secrets.
    Log(String),
}

const POLL: Duration = Duration::from_millis(300);
/// A restart can take the port away for a moment.
const GONE: Duration = Duration::from_secs(3);

/// Runs until the other side hangs up or asks to leave.
pub fn run(
    device: &mut dyn Device,
    tasks: &Receiver<Task>,
    news: &Sender<News>,
    stop: &AtomicBool,
) {
    let mut next = None;
    while let Some(task) = next.take().or_else(|| tasks.recv().ok()) {
        let tell = |n| {
            let _ = news.send(n);
        };
        match task {
            Task::Wait { finished } => next = wait(device, finished, tasks, news),
            Task::Open(port) => {
                let result = examine(device, port);
                explain(device, news);
                tell(News::Opened(result));
            }
            Task::Backup { path, size } => {
                let result = back_up(device, &path, size, news, stop);
                explain(device, news);
                tell(News::BackedUp(result));
            }
            Task::Write(plan) => {
                let result = install(device, &plan, news, stop);
                explain(device, news);
                tell(News::Finished(result));
            }
            Task::Rewrite { plan, port, mac } => {
                let result = reconnect(device, &port, &mac)
                    .and_then(|()| install(device, &plan, news, stop));
                explain(device, news);
                tell(News::Finished(result));
            }
            Task::Start {
                port,
                greeting,
                network,
            } => {
                if device.restart().is_err() {
                    explain(device, news);
                }
                let provisioning = Provisioning::new(greeting, network);
                next = converse(device, &port, provisioning, tasks, news);
            }
            Task::Leave => {
                let _ = device.restart();
                return;
            }
        }
    }
    let _ = device.restart();
}

fn explain(device: &mut dyn Device, news: &Sender<News>) {
    if let Some(detail) = device.detail() {
        let _ = news.send(News::Log(detail));
    }
}

fn wait(
    device: &mut dyn Device,
    mut finished: Option<Port>,
    tasks: &Receiver<Task>,
    news: &Sender<News>,
) -> Option<Task> {
    let mut last = Vec::new();
    loop {
        let mut ports = device.ports();
        // The same port counts again after its board was removed.
        finished = finished.filter(|f| ports.contains(f));
        ports.retain(|p| Some(p) != finished.as_ref());
        if ports != last {
            last.clone_from(&ports);
            news.send(News::Ports(ports)).ok()?;
        }
        match tasks.recv_timeout(POLL) {
            Ok(task) => return Some(task),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

pub fn examine(device: &mut dyn Device, port: Port) -> Result<Board, Fault> {
    let chip = device.connect(&port)?;
    let mut head = Secret::with_capacity(HEAD as usize);
    let mut used = Vec::new();
    for at in (0..HEAD).step_by(BLOCK as usize) {
        let block = Secret::new(device.read(at, BLOCK)?);
        used.push(block.bytes().iter().any(|&b| b != 0xff));
        head.extend(block.bytes());
    }
    for at in (HEAD..chip.flash.min(SCAN)).step_by(BLOCK as usize) {
        used.push(!device.is_blank(at, BLOCK)?);
    }
    Board::new(port, chip, head, used, |at| {
        device.read(at, DESCRIPTOR_END.next_multiple_of(512) as u32)
    })
}

/// Finds the board again, also if its port has a new name.
pub fn reconnect(device: &mut dyn Device, port: &Port, mac: &str) -> Result<(), Fault> {
    let ports = device.ports();
    let port = match &ports[..] {
        _ if ports.contains(port) => port,
        [only] => only,
        _ => return Err(Fault::NoAnswer),
    };
    if device.connect(port)?.mac != mac {
        let _ = device.restart();
        return Err(Fault::OtherBoard);
    }
    Ok(())
}

fn back_up(
    device: &mut dyn Device,
    path: &Path,
    size: u32,
    news: &Sender<News>,
    stop: &AtomicBool,
) -> Result<(), Fault> {
    let failed = |e: io::Error| Fault::File(e.kind().to_string());
    let mut file = files::create_private(path).map_err(failed)?;
    let mut copy = || {
        for at in (0..size).step_by(BLOCK as usize) {
            if stop.load(Ordering::Relaxed) {
                return Err(Fault::Stopped);
            }
            let block = Secret::new(device.read(at, BLOCK)?);
            file.write_all(block.bytes()).map_err(failed)?;
            let _ = news.send(News::Saved(at + BLOCK));
        }
        file.sync_all().map_err(failed)
    };
    let result = copy();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Writes the steps in order. The user can stop until the slot is complete.
/// After that only seconds remain, and stopping would do harm.
pub fn install(
    device: &mut dyn Device,
    plan: &Plan,
    news: &Sender<News>,
    stop: &AtomicBool,
) -> Result<(), Fault> {
    let mut harmless = true;
    for (i, step) in plan.steps.iter().enumerate() {
        if harmless && stop.load(Ordering::Relaxed) {
            return Err(Fault::Stopped);
        }
        harmless &= matches!(step.area, Area::Slot(_));
        match &step.data {
            Some(data) => device.write(step.offset, data)?,
            None => device.erase(step.offset, step.size)?,
        }
        let _ = news.send(News::Written(i + 1));
    }
    Ok(())
}

fn converse(
    device: &mut dyn Device,
    port: &Port,
    mut provisioning: Provisioning,
    tasks: &Receiver<Task>,
    news: &Sender<News>,
) -> Option<Task> {
    let mut stream: Option<Box<dyn Stream>> = None;
    let mut decoder = Decoder::default();
    let mut lost = Instant::now();
    let mut told = false;
    let mut buf = [0; 1024];
    loop {
        match tasks.try_recv() {
            Ok(task) => return Some(task),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return None,
        }
        let Some(open) = &mut stream else {
            match device.listen(port) {
                Ok(s) => (stream, decoder, told) = (Some(s), Decoder::default(), false),
                Err(_) => {
                    if lost.elapsed() > GONE && !told {
                        told = true;
                        explain(device, news);
                        news.send(News::Unplugged).ok()?;
                    }
                    sleep(Duration::from_millis(100));
                }
            }
            continue;
        };
        let received = match open.read(&mut buf) {
            Ok(0) => Err(io::ErrorKind::UnexpectedEof),
            Ok(n) => Ok(n),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(e.kind()),
        };
        let mut good = received.is_ok();
        for &b in &buf[..received.unwrap_or(0)] {
            let Some(report) = decoder.push(b).and_then(|chunk| Report::parse(&chunk)) else {
                continue;
            };
            let outdated = provisioning.is_outdated(&report);
            for frame in provisioning.answer(&report) {
                good &= open.write_all(frame.bytes()).is_ok();
            }
            if !outdated {
                news.send(News::Heard(report)).ok()?;
            }
        }
        if !good {
            (stream, lost) = (None, Instant::now());
        }
    }
}
