//! The guide through an installation: the state machine, the thread that talks to the
//! board, and the note in the list of boards. The terminal and the page share it.
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use sprout::app::{App, Effect};
use sprout::files;
use sprout::remote;
use sprout::store::{self, Store};
use sprout::usb::Usb;
use sprout::version::Build;
use sprout::work::{self, News, Task};

pub struct Guide {
    pub app: App,
    pub quit: bool,
    /// The address of the last board that went into the list
    pub noted: Option<String>,
    tasks: Sender<Task>,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
    clock: Instant,
}

impl Guide {
    /// `port`, `no_reset`: see [`Usb::new`]. `starts`: where to look for built images.
    pub fn start(port: Option<String>, no_reset: bool, starts: &[PathBuf]) -> Self {
        let (tasks, task_list) = channel();
        let (news_sender, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = thread::spawn({
            let stop = stop.clone();
            move || {
                let mut device = Usb::new(port, no_reset);
                work::run(&mut device, &task_list, &news_sender, &stop);
            }
        });
        let (app, effects) = App::new(files::built(starts), remote::own_tailnet_address());
        let mut guide = Self {
            app,
            quit: false,
            noted: None,
            tasks,
            news,
            stop,
            worker,
            clock: Instant::now(),
        };
        guide.carry_out(effects);
        guide
    }

    /// Handles what the board has reported. Returns whether there was something.
    pub fn turn(&mut self, store: &Store) -> io::Result<bool> {
        self.app.tick(self.clock.elapsed());
        let mut changed = false;
        loop {
            let effects = match self.news.try_recv() {
                Ok(n) => self.app.news(n),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("the part that talks to the board failed"));
                }
            };
            changed = true;
            self.carry_out(effects);
        }
        let label = self.app.label().map(str::to_owned);
        if let Some((address, project, build, network)) = self.app.installed() {
            let address = address.to_string();
            // It says its version when the list asks it.
            let runs = Build {
                project: project.into(),
                id: build.into(),
                ..Build::default()
            };
            if self.noted.as_ref() != Some(&address) {
                let change = store.change(|all| {
                    store::remember(all, &address, &runs);
                    store::add_network(all, &address, &network);
                    if let Some(label) = &label {
                        store::call(all, &address, label);
                    }
                });
                self.noted = Some(address);
                if change.is_err() {
                    let text = "The list of boards on this computer was not changed.";
                    self.app.outcome(text);
                }
            }
        }
        Ok(changed)
    }

    pub fn seconds(&self) -> u64 {
        self.clock.elapsed().as_secs()
    }

    pub fn carry_out(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Do(task) => {
                    self.stop.store(false, Ordering::Relaxed);
                    // Without a worker the news channel reports it.
                    let _ = self.tasks.send(task);
                }
                Effect::Stop => self.stop.store(true, Ordering::Relaxed),
                Effect::Quit => self.quit = true,
                Effect::Browse(url) => self.app.outcome(match crate::browse(&url.0) {
                    Ok(_) => "The link opens in your browser.",
                    Err(_) => "No browser was found. Copy the link instead.",
                }),
                Effect::Copy(url) => self.app.outcome(match crate::copy(&url.0) {
                    Ok(text) => text,
                    Err(_) => "Copying failed. Select the link instead.",
                }),
                Effect::CopyKey(key) => self.app.outcome(match crate::copy(&key) {
                    Ok(text) => text,
                    Err(_) => "Copying failed. Select the key instead.",
                }),
            }
        }
    }

    /// Ends the step that goes on and starts the program on the board.
    pub fn end(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tasks.send(Task::Leave);
        let patience = Instant::now();
        while !self.worker.is_finished() && patience.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
    }
}
