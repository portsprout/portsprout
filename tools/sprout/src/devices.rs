//! The list of boards on the screen, or as text if the output is not a terminal.
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use sprout::fleet::{Effect, Fleet, News, Source};
use sprout::github::Releases;
use sprout::remote::{Info, Remote, Trouble, explain};
use sprout::store::{self, Store};
use sprout::ui::{self, Theme};
use sprout::version::Build;
use sprout::{files, service};

fn ask(address: &str) -> Result<(String, Info), Trouble> {
    Remote::new(address)?.look()
}

/// One line per board, for other programs. A further column is always the last one.
pub fn print(store: &Store, releases: &Releases) -> io::Result<()> {
    let asked = store.list()?.into_iter().map(|d| {
        thread::spawn(move || {
            let answer = ask(&d.address);
            (d, answer)
        })
    });
    let asked: Vec<_> = asked.collect();
    let catalog = match asked.is_empty() {
        true => releases.known(),
        false => releases.look(false),
    };
    for thread in asked {
        let Ok((d, answer)) = thread.join() else {
            continue;
        };
        let (state, runs) = match &answer {
            Ok((project, info)) => ("answers", Build::on_board(project, info)),
            Err(_) => ("silent", d.runs()),
        };
        let service = service::by_project(&runs.project).map_or(&runs.project[..], |s| s.name);
        let (build, version) = (&runs.id, &runs.version);
        let newest = catalog.newest(&runs.project).unwrap_or_default();
        println!(
            "{}\t{}\t{service}\t{build}\t{state}\t{version}\t{newest}",
            d.name, d.address
        );
    }
    Ok(())
}

pub fn run(
    terminal: &mut DefaultTerminal,
    theme: Theme,
    private: bool,
    store: &Store,
    releases: &Releases,
    starts: &[PathBuf],
    ended: &AtomicBool,
) -> io::Result<()> {
    let (sender, news) = channel();
    let clock = Instant::now();
    let (mut fleet, effects) = Fleet::new(store.list()?, files::built(starts), private);
    fleet.news(News::Releases(releases.known()));
    let mut quit = carry_out(effects, &mut fleet, store, releases, &sender);
    while !quit && !ended.load(Ordering::Relaxed) {
        let mut effects = fleet.tick(clock.elapsed());
        effects.extend(receive(&news, &mut fleet, store)?);
        fleet.expire(store::now());
        terminal.draw(|f| ui::draw_fleet(f, &fleet.view(), theme))?;
        if let Some(event) = crate::input::next(Duration::from_millis(50))?
            && let Some(key) = crate::key(event)
        {
            effects.extend(fleet.key(key));
        }
        quit = carry_out(effects, &mut fleet, store, releases, &sender);
    }
    Ok(())
}

pub fn receive(news: &Receiver<News>, fleet: &mut Fleet, store: &Store) -> io::Result<Vec<Effect>> {
    let mut effects = Vec::new();
    while let Ok(n) = news.try_recv() {
        if matches!(n, News::Added(Ok(_))) {
            fleet.stored(store.list()?);
        }
        effects.extend(fleet.news(n));
    }
    Ok(effects)
}

/// Returns whether the program ends.
pub fn carry_out(
    effects: Vec<Effect>,
    fleet: &mut Fleet,
    store: &Store,
    releases: &Releases,
    news: &Sender<News>,
) -> bool {
    for effect in effects {
        let news = news.clone();
        let changed = match effect {
            Effect::Quit => return true,
            Effect::Ask(address) => {
                let store = store.clone();
                thread::spawn(move || {
                    let answer = ask(&address);
                    if let Ok((project, info)) = &answer {
                        // Only what this screen shows anyway is lost if this fails.
                        let _ = store.change(|all| {
                            if all.iter().any(|d| d.address == address) {
                                store::remember(all, &address, &Build::on_board(project, info));
                            }
                        });
                    }
                    let _ = news.send(News::Answer(address, answer));
                });
                continue;
            }
            Effect::Look(now) => {
                let releases = releases.clone();
                thread::spawn(move || {
                    let _ = news.send(News::Releases(releases.look(now)));
                });
                continue;
            }
            Effect::Update(address, source) => {
                let releases = releases.clone();
                thread::spawn(move || {
                    let image = match source {
                        Source::Here(image) => Ok(image),
                        Source::Published(p) => releases.image(&p),
                    };
                    let image = match image {
                        Ok(image) => image,
                        Err(why) => {
                            let _ = news.send(News::Updated(address, Err(why)));
                            return;
                        }
                    };
                    let file = image.file();
                    let sent = |sent| {
                        let _ = news.send(News::Sent {
                            address: address.clone(),
                            sent,
                            total: file.len(),
                        });
                    };
                    let result = Remote::new(&address)
                        .and_then(|board| board.update(file, &image.build, sent))
                        .map_err(explain);
                    let _ = news.send(News::Updated(address, result));
                });
                continue;
            }
            Effect::Add(text) => {
                let store = store.clone();
                thread::spawn(move || {
                    let found = Remote::new(&text).and_then(|board| {
                        let (project, info) = board.look()?;
                        Ok((board.address(), Build::on_board(&project, &info)))
                    });
                    let _ = news.send(match found {
                        Err(e) => News::Added(Err(explain(e))),
                        Ok((address, runs)) => News::Added(
                            store
                                .change(|all| store::remember(all, &address, &runs))
                                .map(|()| address)
                                .map_err(|e| format!("The list was not changed: {e}.")),
                        ),
                    });
                });
                continue;
            }
            Effect::Rename(address, name) => store
                .change(|all| store::rename(all, &address, &name))
                .map(|r| r.unwrap_or_else(|why| fleet.say(why))),
            Effect::Forget(address) => store.change(|all| all.retain(|d| d.address != address)),
        };
        match changed.and_then(|()| store.list()) {
            Ok(list) => fleet.stored(list),
            Err(e) => fleet.say(format!("The list was not changed: {e}.")),
        }
    }
    false
}
