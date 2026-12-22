// SPDX-License-Identifier: Apache-2.0
//! Whether a folder can be looked into right now. A system can hold a folder
//! back until the person answers its own question about it, and a look
//! inside then waits with no end. Nothing here answers that question: a
//! folder held back is left alone and asked about again later.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Looks into a folder. `false`: the system gave the look up with no answer,
/// so the folder is still held back.
type Probe = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

#[derive(Clone, Copy)]
enum State {
    /// A look began then and has not come back: the only one for its area,
    /// however many ask meanwhile.
    Asking(Instant),
    Open(Instant),
}

static STATES: Mutex<BTreeMap<PathBuf, State>> = Mutex::new(BTreeMap::new());
/// Outside home, as far down as a person's own folders start when home is
/// another's or unknown: `/Users/<name>/Documents/<folder>`.
const BELOW_ROOT: usize = 4;
/// An area that answered is not asked again for this long.
const OPEN_FOR: Duration = Duration::from_secs(60);

fn states() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, State>> {
    STATES.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct Looks {
    home: Option<PathBuf>,
    probe: Probe,
    limit: Duration,
    /// How many folders below the root count as areas, outside home.
    below_root: usize,
    /// No folder is looked into at all.
    none: bool,
    seen: RefCell<BTreeMap<PathBuf, bool>>,
}

impl Looks {
    /// One second for an area to answer.
    pub(crate) fn here(home: Option<&Path>) -> Self {
        let probe = |area: &Path| {
            let first = std::fs::read_dir(area)
                .and_then(|mut entries| entries.next().transpose().map(|_| ()));
            // macOS ends a look at a folder it holds back with "interrupted"
            // after some seconds, and opening a file in it would be tried
            // again with no end. Any other error is an answer.
            !matches!(first, Err(error) if error.kind() == std::io::ErrorKind::Interrupted)
        };
        Self::with(home, Arc::new(probe), Duration::from_secs(1))
    }

    pub(crate) fn with(home: Option<&Path>, probe: Probe, limit: Duration) -> Self {
        Self {
            home: home.map(Path::to_path_buf),
            probe,
            limit,
            below_root: BELOW_ROOT,
            none: false,
            seen: RefCell::default(),
        }
    }

    /// Every folder counts as held back: nothing is looked into.
    pub(crate) fn none() -> Self {
        Self {
            none: true,
            ..Self::with(None, Arc::new(|_: &Path| true), Duration::ZERO)
        }
    }

    #[cfg(test)]
    pub(crate) fn below_root(mut self, folders: usize) -> Self {
        self.below_root = folders;
        self
    }

    pub(crate) fn is_none(&self) -> bool {
        self.none
    }

    /// The areas that gave no answer in this read, as the person knows them:
    /// below home without it, elsewhere in full.
    pub(crate) fn held_folders(&self) -> Vec<String> {
        let seen = self.seen.borrow();
        let held = seen.iter().filter(|(_, held)| **held);
        held.map(|(area, _)| {
            let home = self.home.as_deref();
            let below = home.and_then(|home| area.strip_prefix(home).ok());
            below.unwrap_or(area).display().to_string()
        })
        .collect()
    }

    /// Whether a look at `path` would wait: its area gave no answer in time.
    /// Areas are the one or two folders below home; for a path outside the
    /// home given here (a memory noted under another home, a disk), the
    /// first folders below the root.
    pub(crate) fn held(&self, path: &Path) -> bool {
        if self.none {
            return true;
        }
        let (base, folders) = match self.home.as_deref() {
            Some(home) if path.starts_with(home) => (home, 2),
            _ => match path.ancestors().last() {
                Some(root) if !root.as_os_str().is_empty() => (root, self.below_root),
                _ => return false,
            },
        };
        let Ok(rest) = path.strip_prefix(base) else {
            return false;
        };
        let mut area = base.to_path_buf();
        rest.components().take(folders).any(|part| {
            area.push(part);
            self.area_held(&area)
        })
    }

    fn area_held(&self, area: &Path) -> bool {
        if let Some(held) = self.seen.borrow().get(area) {
            return *held;
        }
        let held = self.ask(area);
        self.seen.borrow_mut().insert(area.to_path_buf(), held);
        held
    }

    fn ask(&self, area: &Path) -> bool {
        let began = {
            let mut all = states();
            match all.get(area).copied() {
                Some(State::Open(at)) if at.elapsed() < OPEN_FOR => return false,
                Some(State::Asking(began)) => began,
                _ => {
                    let began = Instant::now();
                    all.insert(area.to_path_buf(), State::Asking(began));
                    let (probe, asked) = (self.probe.clone(), area.to_path_buf());
                    let look = std::thread::Builder::new()
                        .name("folder-look".into())
                        .spawn(move || {
                            if probe(&asked) {
                                states().insert(asked, State::Open(Instant::now()));
                            } else {
                                // Asked again at the next read.
                                states().remove(&asked);
                            }
                        });
                    if look.is_err() {
                        // No look could start: not looked into, asked again next time.
                        all.remove(area);
                        return true;
                    }
                    began
                }
            }
        };
        // Wait for the one look, whoever began it, until its time is up.
        loop {
            if matches!(states().get(area), Some(State::Open(_))) {
                return false;
            }
            if began.elapsed() >= self.limit {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn ux_mem_11_a_held_folder_under_another_home_is_not_looked_into() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap();
        let waiting = Arc::new(AtomicBool::new(true));
        let probe = {
            let (waiting, area) = (waiting.clone(), real.join("Papers"));
            move |path: &Path| {
                while path == area && waiting.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                true
            }
        };
        // A daemon run with a stand-in home, reading folders of the real one.
        let stand_in = real.join("stand-in");
        let looks = Looks::with(Some(&stand_in), Arc::new(probe), Duration::from_millis(300))
            .below_root(real.components().count());
        assert!(looks.held(&real.join("Papers/shop/docs")));
        assert!(!looks.held(&real.join("code/garden")));
        assert!(!looks.held(&stand_in.join("code")));
        waiting.store(false, Ordering::SeqCst);
    }

    /// macOS gives up a look at `~/Documents` after some seconds while its
    /// question waits. That is no answer: looking in then never came back.
    #[test]
    fn ux_mem_11_a_look_the_system_gave_up_leaves_the_folder_held() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let allowed = Arc::new(AtomicBool::new(false));
        let probe: Probe = {
            let allowed = allowed.clone();
            Arc::new(move |_: &Path| allowed.load(Ordering::SeqCst))
        };
        let held = || {
            Looks::with(Some(&home), probe.clone(), Duration::from_millis(50))
                .held(&home.join("Documents/shop"))
        };
        assert!(held());
        assert!(held(), "an interrupted look must not count as an answer");
        allowed.store(true, Ordering::SeqCst);
        assert!(!held(), "it is asked again and read once allowed");
    }
}
