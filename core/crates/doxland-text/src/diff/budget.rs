use core::fmt;

const POLL_EVERY: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Exhausted;

pub(crate) struct Budget<'a> {
    steps: u64,
    cap: u64,
    polls: u32,
    timed_out: bool,
    expired: &'a mut dyn FnMut() -> bool,
}

impl fmt::Debug for Budget<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Budget")
            .field("steps", &self.steps)
            .field("cap", &self.cap)
            .field("timed_out", &self.timed_out)
            .finish_non_exhaustive()
    }
}

impl<'a> Budget<'a> {
    pub(crate) fn new(cap: u64, expired: &'a mut dyn FnMut() -> bool) -> Budget<'a> {
        Budget {
            steps: 0,
            cap,
            polls: 0,
            timed_out: false,
            expired,
        }
    }

    pub(crate) fn restart(&mut self, cap: u64) {
        self.steps = 0;
        self.cap = cap;
    }

    pub(crate) fn timed_out(&self) -> bool {
        self.timed_out
    }

    pub(crate) fn spend(&mut self, steps: usize) -> Result<(), Exhausted> {
        if self.timed_out {
            return Err(Exhausted);
        }
        self.steps = self
            .steps
            .saturating_add(u64::try_from(steps).unwrap_or(u64::MAX));
        if self.steps > self.cap {
            return Err(Exhausted);
        }
        if self.polls == 0 && (self.expired)() {
            self.timed_out = true;
            return Err(Exhausted);
        }
        self.polls = (self.polls + 1) % POLL_EVERY;
        Ok(())
    }
}
