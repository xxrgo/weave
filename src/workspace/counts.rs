//! Test-only counts of successful live candidate reads. The test thread
//! gives each candidate a handle before dispatch, including parallel reads.
use std::sync::{Arc, Mutex};

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Work {
    pub reads: (usize, usize),
    pub classified: (usize, usize),
    pub digested: (usize, usize),
    pub compared: (usize, usize),
}

#[derive(Default, Clone)]
pub(super) struct Meter(Arc<Mutex<Work>>);

thread_local! { static METER: Meter = Meter::default(); }

pub(super) fn current() -> Meter {
    METER.with(Clone::clone)
}

pub(crate) fn take() -> Work {
    std::mem::take(&mut *current().0.lock().unwrap())
}

fn add(counter: &mut (usize, usize), bytes: usize) {
    counter.0 += 1;
    counter.1 += bytes;
}

impl Meter {
    pub(super) fn read(&self, bytes: usize) {
        add(&mut self.0.lock().unwrap().reads, bytes);
    }

    pub(super) fn classified(&self, bytes: usize) {
        add(&mut self.0.lock().unwrap().classified, bytes);
    }

    pub(super) fn digested(&self, bytes: usize) {
        add(&mut self.0.lock().unwrap().digested, bytes);
    }

    pub(super) fn compared(&self, bytes: usize) {
        add(&mut self.0.lock().unwrap().compared, bytes);
    }
}
