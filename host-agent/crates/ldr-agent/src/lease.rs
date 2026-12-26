//! Control leases: at most one per instance, each bound to a WebSocket.
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use ldr_media::Target;

use crate::{error::Code, input::InputHandle, ldplayer::InstanceId};

/// One WebSocket connection.
pub type ConnId = u64;

#[derive(Clone)]
pub struct Lease {
    pub conn: ConnId,
    pub user_id: i64,
    pub username: String,
    pub target: Target,
    pub input: InputHandle,
    pub last_input: Instant,
}

pub struct Leases {
    idle: Duration,
    map: Mutex<HashMap<InstanceId, Lease>>,
}

impl Leases {
    pub fn new(idle: Duration) -> Self {
        Self { idle, map: Mutex::default() }
    }

    fn map(&self) -> MutexGuard<'_, HashMap<InstanceId, Lease>> {
        self.map.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Grants the lease that `open` creates. The same user may take it over from another of their
    /// connections (a phone that reconnects before its old socket has timed out); the lease it
    /// replaces is returned and must be ended by the caller.
    pub fn grant(
        &self,
        id: InstanceId,
        conn: ConnId,
        user_id: i64,
        open: impl FnOnce() -> Lease,
    ) -> Result<Option<Lease>, Code> {
        let mut map = self.map();
        match map.get(&id) {
            Some(held) if held.user_id != user_id => return Err(Code::LeaseHeldByOther),
            Some(held) if held.conn == conn => return Ok(None),
            _ => {}
        }
        Ok(map.insert(id, open()))
    }

    pub fn holder(&self, id: InstanceId) -> Option<Lease> {
        self.map().get(&id).cloned()
    }

    /// The holder did something: the idle time starts again.
    pub fn touch(&self, id: InstanceId, now: Instant) {
        if let Some(lease) = self.map().get_mut(&id) {
            lease.last_input = now;
        }
    }

    /// Takes away the lease on `id`, whoever has it.
    pub fn revoke(&self, id: InstanceId) -> Option<Lease> {
        self.map().remove(&id)
    }

    /// Takes away the lease on `id` if this connection has it.
    pub fn release(&self, id: InstanceId, conn: ConnId) -> Option<Lease> {
        let mut map = self.map();
        if map.get(&id)?.conn != conn {
            return None;
        }
        map.remove(&id)
    }

    /// Takes away leases that are idle, whose input thread failed, or that `keep` rejects.
    pub fn expire(
        &self,
        now: Instant,
        keep: impl Fn(InstanceId, &Lease) -> bool,
    ) -> Vec<(InstanceId, Lease)> {
        self.map()
            .extract_if(|id, l| {
                let idle = now.saturating_duration_since(l.last_input) >= self.idle;
                idle || l.input.failed() || !keep(*id, l)
            })
            .collect()
    }

    pub fn used(&self) -> usize {
        self.map().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u16) -> InstanceId {
        format!("ld9:{n}").parse().unwrap()
    }

    fn grant(l: &Leases, inst: u16, conn: ConnId, user: i64, now: Instant) -> Result<bool, Code> {
        let new = || Lease {
            conn,
            user_id: user,
            username: "u".into(),
            target: Target { top_hwnd: 1, render_hwnd: 2 },
            input: InputHandle::default(),
            last_input: now,
        };
        l.grant(id(inst), conn, user, new).map(|replaced| replaced.is_some())
    }

    fn leases() -> (Leases, Instant) {
        (Leases::new(Duration::from_secs(60)), Instant::now())
    }

    #[test]
    fn one_holder_per_instance_and_any_number_in_total() {
        let (l, t) = leases();
        assert_eq!(grant(&l, 1, 10, 1, t), Ok(false));
        assert_eq!(grant(&l, 1, 20, 2, t), Err(Code::LeaseHeldByOther));
        assert_eq!(grant(&l, 1, 10, 1, t), Ok(false), "asking again changes nothing");
        for n in 2..=40 {
            assert_eq!(grant(&l, n, 20 + u64::from(n), 2, t), Ok(false));
        }
        assert!(l.release(id(1), 10).is_some());
        assert_eq!(grant(&l, 1, 20, 2, t), Ok(false));
    }

    #[test]
    fn a_user_takes_over_their_own_lease() {
        let (l, t) = leases();
        grant(&l, 1, 1, 1, t).unwrap();
        assert_eq!(grant(&l, 1, 99, 1, t), Ok(true));
        assert_eq!(l.holder(id(1)).unwrap().conn, 99);
        assert!(l.release(id(1), 1).is_none(), "the old socket can no longer release it");
    }

    #[test]
    fn idle_leases_end_and_activity_keeps_them() {
        let (l, t) = leases();
        grant(&l, 1, 1, 1, t).unwrap();
        grant(&l, 2, 2, 1, t).unwrap();
        l.touch(id(1), t + Duration::from_secs(30));
        let ended = l.expire(t + Duration::from_secs(60), |_, _| true);
        assert_eq!(ended.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [id(2)]);
        assert_eq!(l.expire(t, |i, _| i != id(1)).len(), 1);
    }
}
