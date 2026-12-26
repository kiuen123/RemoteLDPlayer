//! The bounded outgoing queue of one client.
use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard, PoisonError},
};

use bytes::Bytes;
use tokio::sync::Notify;

/// Half a second at 60 fps. A client further behind than this is better off with a new IDR.
const MAX_FRAMES: usize = 30;
const MAX_CONTROL: usize = 256;

pub const CLOSE_AWAY: u16 = 1001;
pub const CLOSE_PROTOCOL: u16 = 1002;
pub const CLOSE_POLICY: u16 = 1008;

#[derive(Debug, PartialEq)]
pub enum Out {
    Message(Bytes),
    Close(u16),
}

struct State {
    control: VecDeque<Bytes>,
    /// Not sent yet, and always before `frames`.
    config: Option<Bytes>,
    frames: VecDeque<Bytes>,
    /// The client lacks the reference for the next P-frame.
    wait_idr: bool,
    dropped: u32,
    close: Option<u16>,
}

pub struct ClientQueue {
    state: Mutex<State>,
    ready: Notify,
    closed: Notify,
}

impl Default for ClientQueue {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                control: VecDeque::new(),
                config: None,
                frames: VecDeque::new(),
                wait_idr: true,
                dropped: 0,
                close: None,
            }),
            ready: Notify::new(),
            closed: Notify::new(),
        }
    }
}

impl ClientQueue {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Everything but video. Goes out before waiting frames.
    pub fn push_control(&self, message: Bytes) {
        let mut s = self.state();
        if s.control.len() >= MAX_CONTROL {
            drop(s);
            self.close(CLOSE_POLICY);
            return;
        }
        s.control.push_back(message);
        drop(s);
        self.ready.notify_one();
    }

    /// The stream changes: frames of the old one are useless, the next frame must be an IDR.
    pub fn push_config(&self, message: Bytes) {
        let mut s = self.state();
        s.dropped = s.dropped.saturating_add(s.frames.len() as u32);
        s.frames.clear();
        s.config = Some(message);
        s.wait_idr = true;
        drop(s);
        self.ready.notify_one();
    }

    /// Returns true when the client now needs a new IDR because its queue has overflowed.
    #[must_use]
    pub fn push_frame(&self, key: bool, message: &Bytes) -> bool {
        let mut s = self.state();
        if s.wait_idr && !key {
            s.dropped = s.dropped.saturating_add(1);
            return false;
        }
        if s.frames.len() >= MAX_FRAMES {
            s.dropped = s.dropped.saturating_add(s.frames.len() as u32);
            s.frames.clear();
            if !key {
                s.dropped = s.dropped.saturating_add(1);
                s.wait_idr = true;
                return true;
            }
        }
        s.wait_idr = false;
        s.frames.push_back(message.clone());
        drop(s);
        self.ready.notify_one();
        false
    }

    pub fn dropped(&self) -> u32 {
        self.state().dropped
    }

    /// Ends the connection. Control messages already queued are still sent, video is not.
    pub fn close(&self, code: u16) {
        self.state().close.get_or_insert(code);
        self.ready.notify_one();
        self.closed.notify_one();
    }

    pub fn is_closed(&self) -> bool {
        self.state().close.is_some()
    }

    /// For the reader task.
    pub async fn closed(&self) {
        while !self.is_closed() {
            self.closed.notified().await;
        }
    }

    /// For the writer task.
    pub async fn next(&self) -> Out {
        loop {
            if let Some(out) = self.pop() {
                return out;
            }
            self.ready.notified().await;
        }
    }

    fn pop(&self) -> Option<Out> {
        let mut s = self.state();
        if let Some(message) = s.control.pop_front() {
            return Some(Out::Message(message));
        }
        if let Some(code) = s.close {
            return Some(Out::Close(code));
        }
        s.config.take().or_else(|| s.frames.pop_front()).map(Out::Message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(s: &str) -> Bytes {
        Bytes::copy_from_slice(s.as_bytes())
    }

    fn drain(q: &ClientQueue) -> Vec<String> {
        std::iter::from_fn(|| q.pop())
            .map(|o| match o {
                Out::Message(b) => String::from_utf8(b.to_vec()).unwrap(),
                Out::Close(c) => panic!("closed with {c}"),
            })
            .collect()
    }

    #[test]
    fn a_new_client_gets_nothing_before_the_first_idr() {
        let q = ClientQueue::default();
        q.push_config(msg("config"));
        assert!(!q.push_frame(false, &msg("p0")));
        assert!(!q.push_frame(true, &msg("i1")));
        assert!(!q.push_frame(false, &msg("p2")));
        assert_eq!(drain(&q), ["config", "i1", "p2"]);
        assert_eq!(q.dropped(), 1);
    }

    #[test]
    fn overflow_drops_everything_until_the_next_idr() {
        let q = ClientQueue::default();
        q.push_config(msg("config"));
        let _ = q.push_frame(true, &msg("i"));
        for _ in 1..MAX_FRAMES {
            assert!(!q.push_frame(false, &msg("p")));
        }
        assert!(q.push_frame(false, &msg("p")), "asks for an IDR");
        assert!(!q.push_frame(false, &msg("p")), "but only once");
        assert_eq!(q.dropped() as usize, MAX_FRAMES + 2);
        let _ = q.push_frame(true, &msg("i2"));
        let _ = q.push_frame(false, &msg("p2"));
        assert_eq!(drain(&q), ["config", "i2", "p2"], "the config must survive");
    }

    #[test]
    fn an_idr_that_meets_a_full_queue_replaces_it() {
        let q = ClientQueue::default();
        let _ = q.push_frame(true, &msg("i"));
        for _ in 1..MAX_FRAMES {
            let _ = q.push_frame(false, &msg("p"));
        }
        assert!(!q.push_frame(true, &msg("i2")));
        assert_eq!(drain(&q), ["i2"]);
    }

    #[test]
    fn a_new_config_discards_frames_of_the_old_stream() {
        let q = ClientQueue::default();
        let _ = q.push_frame(true, &msg("old"));
        q.push_config(msg("config"));
        let _ = q.push_frame(false, &msg("p"));
        let _ = q.push_frame(true, &msg("new"));
        assert_eq!(drain(&q), ["config", "new"]);
    }

    #[test]
    fn control_messages_overtake_video_and_go_out_before_close() {
        let q = ClientQueue::default();
        let _ = q.push_frame(true, &msg("i"));
        q.push_control(msg("status"));
        q.close(CLOSE_POLICY);
        q.close(CLOSE_AWAY);
        assert_eq!(q.pop(), Some(Out::Message(msg("status"))));
        assert_eq!(q.pop(), Some(Out::Close(CLOSE_POLICY)), "the first reason wins");
    }

    #[test]
    fn a_client_that_never_reads_is_closed() {
        let q = ClientQueue::default();
        for _ in 0..=MAX_CONTROL {
            q.push_control(msg("pong"));
        }
        assert!(q.is_closed());
    }
}
