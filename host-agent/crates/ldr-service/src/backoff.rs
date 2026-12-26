use std::time::Duration;

const FIRST: Duration = Duration::from_secs(1);
const MAX: Duration = Duration::from_secs(60);

/// Wait before the next start: 1 s, doubling up to 60 s. An agent that ran longer than the
/// maximum was healthy, so the count begins again.
#[derive(Default)]
pub struct Backoff(Duration);

impl Backoff {
    pub fn next(&mut self, ran: Duration) -> Duration {
        self.0 = if ran > MAX { FIRST } else { (self.0 * 2).clamp(FIRST, MAX) };
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_up_to_a_minute_and_starts_again_after_a_healthy_run() {
        let mut b = Backoff::default();
        let quick = Duration::from_secs(2);
        let waits: Vec<u64> = (0..8).map(|_| b.next(quick).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(b.next(Duration::from_secs(61)).as_secs(), 1);
        assert_eq!(b.next(quick).as_secs(), 2);
    }
}
