use kept_core::Micros;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// The session's clock. Picture and sound are both timed with it.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    start: i64,
    frequency: i64,
}

fn counter() -> i64 {
    let mut t = 0;
    // Cannot fail on any supported Windows version.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

impl Clock {
    pub fn start() -> Self {
        let mut frequency = 0;
        let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
        Self { start: counter(), frequency: frequency.max(1) }
    }

    pub fn now(&self) -> Micros {
        self.from_qpc(counter())
    }

    /// Converts a raw performance counter value.
    pub fn from_qpc(&self, ticks: i64) -> Micros {
        (i128::from(ticks - self.start) * 1_000_000 / i128::from(self.frequency)) as Micros
    }

    /// Converts a counter value that Windows already scaled to 100 ns units.
    pub fn from_100ns(&self, t: i64) -> Micros {
        let start = i128::from(self.start) * 10_000_000 / i128::from(self.frequency);
        ((i128::from(t) - start) / 10) as Micros
    }
}
