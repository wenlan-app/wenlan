// SPDX-License-Identifier: Apache-2.0
//! Whether a folder can be looked into right now. A system can hold a folder
//! back until the person answers its own question about it, and a look
//! inside then waits with no end. Nothing here answers that question: a
//! folder held back is left alone and asked about again later.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

type Probe = Arc<dyn Fn(&Path) + Send + Sync>;

enum State {
    /// A look is still waiting.
    Waiting,
    Open(Instant),
}

static STATES: Mutex<BTreeMap<PathBuf, State>> = Mutex::new(BTreeMap::new());
/// An area that answered is not asked again for this long.
const OPEN_FOR: Duration = Duration::from_secs(60);

pub(crate) struct Looks {
    home: Option<PathBuf>,
    probe: Probe,
    limit: Duration,
    seen: RefCell<BTreeMap<PathBuf, bool>>,
}

impl Looks {
    /// One second for an area to answer.
    pub(crate) fn here(home: Option<&Path>) -> Self {
        let probe = |area: &Path| {
            let _ = std::fs::read_dir(area).map(|mut entries| entries.next().is_some());
        };
        Self::with(home, Arc::new(probe), Duration::from_secs(1))
    }

    pub(crate) fn with(home: Option<&Path>, probe: Probe, limit: Duration) -> Self {
        Self {
            home: home.map(Path::to_path_buf),
            probe,
            limit,
            seen: RefCell::default(),
        }
    }

    /// Whether a look at `path` would wait: its area, one or two folders
    /// below home (or below the root, outside home), gave no answer in time.
    pub(crate) fn held(&self, path: &Path) -> bool {
        let base = match self.home.as_deref() {
            Some(home) if path.starts_with(home) => home,
            _ => match path.ancestors().last() {
                Some(root) if !root.as_os_str().is_empty() => root,
                _ => return false,
            },
        };
        let Ok(rest) = path.strip_prefix(base) else {
            return false;
        };
        let mut area = base.to_path_buf();
        rest.components().take(2).any(|part| {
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
        let states = || STATES.lock().unwrap_or_else(|e| e.into_inner());
        match states().get(area) {
            Some(State::Waiting) => return true,
            Some(State::Open(at)) if at.elapsed() < OPEN_FOR => return false,
            _ => {}
        }
        let (done, answer) = mpsc::channel();
        let (probe, asked) = (self.probe.clone(), area.to_path_buf());
        let look = std::thread::Builder::new()
            .name("folder-look".into())
            .spawn(move || {
                probe(&asked);
                STATES
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(asked, State::Open(Instant::now()));
                let _ = done.send(());
            });
        if look.is_err() {
            return false;
        }
        if answer.recv_timeout(self.limit).is_ok() {
            return false;
        }
        let mut states = states();
        if !matches!(states.get(area), Some(State::Open(_))) {
            states.insert(area.to_path_buf(), State::Waiting);
        }
        true
    }
}
