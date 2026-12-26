//! Shared state, the one authorisation function, and everything that ends a lease or a socket.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use bytes::Bytes;
use ldr_media::EncoderMode;
use tokio::sync::Semaphore;

use crate::{
    api::Metrics,
    auth::{LoginLimiter, Tickets},
    config::Config,
    db::{self, Db, Role, User},
    error::Code,
    hub::Hub,
    input::InputHandle,
    ldplayer::{
        InstanceId, InstanceState, LdPlayer, console::Console, notifications::Notification,
    },
    lease::{ConnId, Lease, Leases},
    macros::Macros,
    media::Media,
    protocol,
    queue::{CLOSE_AWAY, CLOSE_POLICY, ClientQueue},
};

/// What a request wants to do with an instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// See it.
    View,
    /// Start or stop it, run a macro, or take its lease.
    Operate,
    /// Stop its macro, whoever started it.
    StopMacro,
    /// Read what its apps have posted, whoever is using it.
    ReadNotifications,
    /// Act inside it as the lease holder: any connection of the user (REST), or this one.
    Lease(Option<ConnId>),
}

struct Conn {
    user_id: i64,
    login_id: i64,
    instance: InstanceId,
    queue: Arc<ClientQueue>,
}

/// Names of the encoder setting, in the API and the database.
pub const ENCODERS: [(&str, EncoderMode); 3] =
    [("auto", EncoderMode::Auto), ("cpu", EncoderMode::Cpu), ("gpu", EncoderMode::Gpu)];

pub fn encoder_mode(name: &str) -> Option<EncoderMode> {
    ENCODERS.iter().find(|(n, _)| *n == name).map(|(_, mode)| *mode)
}

/// How often every running instance is asked for its notifications.
const NOTIFICATIONS_EVERY: Duration = Duration::from_secs(30);

pub type Thumbnails = Mutex<HashMap<InstanceId, (Instant, Bytes)>>;

pub struct App {
    pub cfg: Config,
    pub db: Db,
    pub ld: LdPlayer,
    pub hub: Hub,
    pub media: Arc<dyn Media>,
    pub leases: Leases,
    pub macros: Macros,
    pub tickets: Tickets,
    pub limiter: LoginLimiter,
    pub metrics: Mutex<Metrics>,
    pub thumbnails: Thumbnails,
    pub thumbnail_slots: Arc<Semaphore>,
    /// How many streams come back at the same time.
    reopen_slots: Semaphore,
    /// By running instance. Those that cannot be asked are missing.
    notifications: Mutex<HashMap<InstanceId, Vec<Notification>>>,
    conns: Mutex<HashMap<ConnId, Conn>>,
    next_conn: AtomicU64,
}

impl App {
    pub fn new(cfg: Config, db: Db, console: Arc<dyn Console>, media: Arc<dyn Media>) -> Arc<Self> {
        let encoder = db.with(|c| db::setting(c, "encoder"));
        let encoder = encoder.unwrap_or_else(|e| {
            tracing::error!("settings: {e:#}");
            None
        });
        let encoder = encoder.and_then(|name| encoder_mode(&name)).unwrap_or(EncoderMode::Cpu);
        let android = db.with(|c| db::setting(c, "android")).ok().flatten().unwrap_or_default();
        let android = android.split(',').filter_map(|id| id.parse().ok()).collect();
        let ld = LdPlayer::new(&cfg, console);
        Arc::new(Self {
            hub: Hub::new(media.clone(), ld.screen_opener(), cfg.window_capture, encoder, android),
            ld,
            leases: Leases::new(Duration::from_secs(cfg.lease_idle_secs)),
            macros: Macros::default(),
            cfg,
            db,
            media,
            tickets: Tickets::default(),
            limiter: LoginLimiter::default(),
            metrics: Mutex::default(),
            thumbnails: Mutex::default(),
            thumbnail_slots: Arc::new(Semaphore::new(2)),
            reopen_slots: Semaphore::new(4),
            notifications: Mutex::default(),
            conns: Mutex::default(),
            next_conn: AtomicU64::new(1),
        })
    }

    /// The only place that decides whether a user may do something to an instance. REST and the
    /// WebSocket both use it.
    pub fn authorize(&self, user: &User, id: InstanceId, need: Need) -> Result<(), Code> {
        let admin = user.role == Role::Admin;
        // Checked before existence, so an id does not tell a stranger whether it exists.
        if !admin && !user.instances.contains(&id.to_string()) {
            return Err(Code::Forbidden);
        }
        if !self.ld.exists(id) {
            return Err(Code::NotFound);
        }
        let holder = self.leases.holder(id);
        match need {
            Need::View => Ok(()),
            Need::Operate | Need::StopMacro | Need::ReadNotifications
                if user.role == Role::Viewer =>
            {
                Err(Code::Forbidden)
            }
            Need::StopMacro | Need::ReadNotifications => Ok(()),
            Need::Operate => {
                // A macro uses the instance as much as a person does.
                let others = |id: i64| id != user.id && !admin;
                if holder.is_some_and(|l| others(l.user_id))
                    || self.macros.user(id).is_some_and(others)
                {
                    return Err(Code::LeaseHeldByOther);
                }
                Ok(())
            }
            Need::Lease(conn) => match holder {
                Some(l)
                    if l.user_id == user.id
                        && user.role != Role::Viewer
                        && conn.is_none_or(|c| c == l.conn) =>
                {
                    Ok(())
                }
                _ => Err(Code::LeaseRequired),
            },
        }
    }

    /// Writes an audit entry in the background.
    pub fn audit(
        &self,
        user: Option<&str>,
        action: &'static str,
        target: Option<String>,
        ok: bool,
    ) {
        let db = self.db.clone();
        let user = user.map(str::to_owned);
        tokio::spawn(async move {
            // A failure is already logged by `call`.
            let _ = db
                .call(move |c| db::audit(c, user.as_deref(), action, target.as_deref(), ok))
                .await;
        });
    }

    fn conns(&self) -> MutexGuard<'_, HashMap<ConnId, Conn>> {
        self.conns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Must happen before the user's rights are read: a change made in between then finds the
    /// connection and closes it.
    pub fn register(
        &self,
        user_id: i64,
        login_id: i64,
        instance: InstanceId,
        queue: Arc<ClientQueue>,
    ) -> ConnId {
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        self.conns().insert(conn, Conn { user_id, login_id, instance, queue });
        conn
    }

    pub fn unregister(&self, conn: ConnId) {
        self.conns().remove(&conn);
    }

    pub fn notify(&self, conn: ConnId, code: Code, arg: u32) {
        if let Some(c) = self.conns().get(&conn) {
            c.queue.push_control(protocol::status(code, arg));
        }
    }

    pub fn notify_viewers(&self, id: InstanceId, code: Code, arg: u32) {
        for c in self.conns().values().filter(|c| c.instance == id) {
            c.queue.push_control(protocol::status(code, arg));
        }
    }

    /// Closes the matching sockets and ends their leases right away.
    fn close_conns(&self, code: u16, matches: impl Fn(&Conn) -> bool) {
        let closing: Vec<(ConnId, InstanceId)> = self
            .conns()
            .iter()
            .filter(|(_, c)| matches(c))
            .map(|(conn, c)| {
                c.queue.close(code);
                (*conn, c.instance)
            })
            .collect();
        for (conn, id) in closing {
            self.release_lease(id, conn);
        }
    }

    pub fn close_login(&self, login_id: i64) {
        self.close_conns(CLOSE_POLICY, |c| c.login_id == login_id);
    }

    /// Ends what the user has open on instances outside `allowed`.
    pub fn enforce_instances(&self, user_id: i64, allowed: &[String]) {
        self.close_conns(CLOSE_POLICY, |c| {
            c.user_id == user_id && !allowed.contains(&c.instance.to_string())
        });
        self.macros.stop(|id, user| user == user_id && !allowed.contains(&id.to_string()));
    }

    /// Acting on an instance takes its lease, unless somebody else is using it.
    pub fn take_control(
        &self,
        user: &User,
        id: InstanceId,
        conn: ConnId,
        queue: &ClientQueue,
    ) -> Result<(), Code> {
        if self.authorize(user, id, Need::Lease(Some(conn))).is_ok() {
            return Ok(());
        }
        self.authorize(user, id, Need::Operate)?;
        if self.leases.holder(id).is_some_and(|l| l.user_id != user.id) {
            return Err(Code::LeaseHeldByOther);
        }
        self.request_lease(user, id, conn, queue)
    }

    /// Gives this connection the lease. The outcome also goes to the client as Status.
    pub fn request_lease(
        &self,
        user: &User,
        id: InstanceId,
        conn: ConnId,
        queue: &ClientQueue,
    ) -> Result<(), Code> {
        // Asking for what one has already is not worth an audit entry, nor is every touch on an
        // instance that is not up.
        let held = self.authorize(user, id, Need::Lease(Some(conn))).is_ok();
        let result = self.grant_lease(user, id, conn);
        // The socket may have been closed by an admin while the lease was being granted.
        if queue.is_closed() {
            self.release_lease(id, conn);
            return Err(Code::LeaseLost);
        }
        let code = result.err().unwrap_or(Code::LeaseGranted);
        queue.push_control(protocol::status(code, 0));
        if !held && result != Err(Code::InstanceNotRunning) {
            self.audit(Some(&user.username), "lease.request", Some(id.to_string()), result.is_ok());
        }
        result
    }

    fn grant_lease(&self, user: &User, id: InstanceId, conn: ConnId) -> Result<(), Code> {
        self.authorize(user, id, Need::Operate)?;
        let (target, ..) = self.ld.target(id).ok_or(Code::InstanceNotRunning)?;
        let replaced = self.leases.grant(id, conn, user.id, || Lease {
            conn,
            user_id: user.id,
            username: user.username.clone(),
            target,
            input: InputHandle::start(self.media.clone(), target, self.ld.touch_opener(id)),
            last_input: Instant::now(),
        })?;
        if let Some(old) = replaced {
            self.lease_ended(id, &old);
        }
        Ok(())
    }

    pub fn release_lease(&self, id: InstanceId, conn: ConnId) {
        if let Some(lease) = self.leases.release(id, conn) {
            self.lease_ended(id, &lease);
        }
    }

    /// Every lease that ends passes through here after it was taken out of `leases`.
    pub fn lease_ended(&self, id: InstanceId, lease: &Lease) {
        lease.input.stop();
        self.macros.lift(id);
        self.notify(lease.conn, Code::LeaseLost, 0);
        self.audit(Some(&lease.username), "lease.end", Some(id.to_string()), true);
    }

    /// Runs until the process ends.
    pub async fn background(self: Arc<Self>) {
        tokio::join!(
            self.ld.poll_loop(),
            self.ld.launch_loop(|id| {
                self.audit(None, "instance.config_reset", Some(id.to_string()), false);
            }),
            self.tick_loop(),
            self.window_loop(),
            self.login_loop(),
            self.notification_loop(),
            crate::api::metrics_loop(&self),
        );
    }

    async fn tick_loop(&self) {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut stats_at = Instant::now();
        loop {
            tick.tick().await;
            let now = Instant::now();
            self.hub.tick(now);
            let ended = self.leases.expire(now, |id, lease| {
                self.ld.target(id).is_some_and(|(target, ..)| target == lease.target)
            });
            for (id, lease) in ended {
                self.lease_ended(id, &lease);
            }
            if now - stats_at >= Duration::from_secs(1) {
                self.hub.send_stats(now - stats_at);
                stats_at = now;
            }
        }
    }

    async fn window_loop(self: &Arc<Self>) {
        let mut refreshed = self.ld.refreshed.subscribe();
        while refreshed.changed().await.is_ok() {
            self.follow_windows();
        }
    }

    /// Each stream comes back on its own, so that an instance that hangs does not hold up others.
    pub fn follow_windows(self: &Arc<Self>) {
        let target_of = |id| self.ld.target(id).map(|(target, ..)| target);
        for (id, target) in self.hub.follow_windows(target_of) {
            let app = self.clone();
            tokio::spawn(async move {
                let _slot = app.reopen_slots.acquire().await;
                app.hub.reopen(id, target).await;
            });
        }
    }

    /// None while it is not known, for example because ADB is off in that instance.
    pub fn notifications(&self, id: InstanceId) -> Option<Vec<Notification>> {
        self.notifications.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned()
    }

    /// One instance after the other, since this is never urgent.
    pub async fn refresh_notifications(&self) {
        let known = || self.notifications.lock().unwrap_or_else(PoisonError::into_inner);
        let list = self.ld.list().into_iter();
        let running: Vec<_> =
            list.filter(|(.., s)| *s == InstanceState::Running).map(|(id, ..)| id).collect();
        known().retain(|id, _| running.contains(id));
        for id in running {
            match self.ld.notifications(id).await {
                Ok(found) => known().insert(id, found),
                Err(_) => known().remove(&id),
            };
        }
    }

    async fn notification_loop(&self) {
        loop {
            self.refresh_notifications().await;
            tokio::time::sleep(NOTIFICATIONS_EVERY).await;
        }
    }

    /// Sockets do not outlive the login they came from.
    async fn login_loop(&self) {
        loop {
            // A socket's login exists before the socket does, so read the sockets first.
            let open: HashSet<i64> = self.conns().values().map(|c| c.login_id).collect();
            if let Ok(alive) = self.db.call(|c| db::purge_expired(c, db::now())).await {
                self.close_conns(CLOSE_POLICY, |c| {
                    open.contains(&c.login_id) && !alive.contains(&c.login_id)
                });
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }

    /// Closes all sockets and stops all streams, which restores the window sizes.
    pub fn shutdown(&self) {
        self.close_conns(CLOSE_AWAY, |_| true);
        self.macros.stop(|_, _| true);
        self.macros.wait_ended(Duration::from_secs(3));
        self.hub.shutdown();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use crate::fake::{FakeConsole, FakeMedia};

    fn user(id: i64, role: Role, instances: &[&str]) -> User {
        let instances = instances.iter().map(|s| (*s).to_owned()).collect();
        User { id, username: format!("u{id}"), role, instances }
    }

    async fn app() -> Arc<App> {
        let cfg = Config { ld9_path: Some("x".into()), ..Config::default() };
        let db = Db::open_in_memory().unwrap();
        let media = Arc::new(FakeMedia::default());
        let app = App::new(cfg, db, Arc::new(FakeConsole::instant()), media);
        app.ld.refresh().await;
        app
    }

    #[tokio::test]
    async fn a_lost_permission_ends_the_lease_without_waiting_for_the_socket() {
        let app = app().await;
        let id = "ld9:3".parse().unwrap();
        let queue = Arc::new(ClientQueue::default());
        let conn = app.register(2, 1, id, queue.clone());
        let holder = user(2, Role::Operator, &["ld9:3"]);
        app.request_lease(&holder, id, conn, &queue).unwrap();
        app.enforce_instances(2, &["ld9:3".into()]);
        assert!(app.leases.holder(id).is_some());

        app.enforce_instances(2, &[]);
        assert!(app.leases.holder(id).is_none());
        assert!(queue.is_closed());
        // The socket has not noticed yet and asks again.
        assert_eq!(app.request_lease(&holder, id, conn, &queue), Err(Code::LeaseLost));
        assert!(app.leases.holder(id).is_none());
    }

    #[tokio::test]
    async fn authorisation_matrix() {
        let app = app().await;

        let admin = user(1, Role::Admin, &[]);
        let holder = user(2, Role::Operator, &["ld9:3"]);
        let other = user(3, Role::Operator, &["ld9:3", "ld9:4", "ld9:99"]);
        let viewer = user(4, Role::Viewer, &["ld9:3"]);
        let ids = ["ld9:3", "ld9:4", "ld9:99"];
        let [held, free, missing] = ids.map(|s| s.parse::<InstanceId>().unwrap());
        app.grant_lease(&holder, held, 7).unwrap();

        use Code::*;
        use Need::*;
        let cases = [
            (&admin, held, View, Result::Ok(())),
            (&admin, held, Operate, Result::Ok(())),
            (&admin, held, Lease(None), Err(LeaseRequired)),
            (&admin, missing, View, Err(NotFound)),
            (&holder, held, View, Result::Ok(())),
            (&holder, held, Operate, Result::Ok(())),
            (&holder, held, Lease(None), Result::Ok(())),
            (&holder, held, Lease(Some(7)), Result::Ok(())),
            (&holder, held, Lease(Some(8)), Err(LeaseRequired)),
            (&holder, free, View, Err(Forbidden)),
            (&holder, free, Operate, Err(Forbidden)),
            (&holder, free, ReadNotifications, Err(Forbidden)),
            (&holder, free, Lease(None), Err(Forbidden)),
            (&holder, missing, View, Err(Forbidden)),
            (&other, held, View, Result::Ok(())),
            (&other, held, Operate, Err(LeaseHeldByOther)),
            (&other, held, ReadNotifications, Result::Ok(())),
            (&other, held, Lease(None), Err(LeaseRequired)),
            (&other, held, Lease(Some(7)), Err(LeaseRequired)),
            (&other, free, Operate, Result::Ok(())),
            (&other, free, Lease(None), Err(LeaseRequired)),
            (&other, missing, View, Err(NotFound)),
            (&viewer, held, View, Result::Ok(())),
            (&viewer, held, Operate, Err(Forbidden)),
            (&viewer, held, ReadNotifications, Err(Forbidden)),
            (&viewer, held, Lease(None), Err(LeaseRequired)),
            (&viewer, free, View, Err(Forbidden)),
        ];
        for (user, id, need, want) in cases {
            assert_eq!(app.authorize(user, id, need), want, "{:?} {id} {need:?}", user.role);
        }
    }
}
