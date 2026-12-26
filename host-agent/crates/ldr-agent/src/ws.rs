//! `GET /ws/{instance_id}?ticket=`: one viewed instance.
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{
        FromRequestParts, Path, Query, Request, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, header},
    response::Response,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use ldr_media::{EncoderMode, Preset, TouchAct};
use serde::Deserialize;
use tokio::{sync::mpsc, time::timeout};

use crate::{
    api::check_origin,
    app::{App, Need},
    auth::Ticket,
    db::{self, Role, User},
    error::Code,
    input::InputCmd,
    ldplayer::InstanceId,
    lease::ConnId,
    macros,
    protocol::{self, Action, Hello, MAX_UPLINK, Mode, ServerHello, Up},
    queue::{CLOSE_AWAY, CLOSE_POLICY, CLOSE_PROTOCOL, ClientQueue, Out},
};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a client may take to accept its last messages.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
/// Jobs a client may have waiting; each takes up to a second.
const MAX_JOBS: usize = 8;

#[derive(Deserialize)]
pub struct TicketQuery {
    ticket: String,
}

pub async fn upgrade(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    request: Request,
) -> Result<Response, Code> {
    check_origin(&app.cfg, &headers)?;
    let (mut parts, _) = request.into_parts();
    let Query(query) =
        Query::<TicketQuery>::try_from_uri(&parts.uri).map_err(|_| Code::Unauthorized)?;
    let ws = WebSocketUpgrade::from_request_parts(&mut parts, &())
        .await
        .map_err(|_| Code::BadRequest)?;
    let ticket = app.tickets.take(&query.ticket, Instant::now()).ok_or(Code::Unauthorized)?;
    if ticket.instance.to_string() != id {
        return Err(Code::Unauthorized);
    }
    // Browsers always send Origin, native Android never does.
    if ticket.web && !headers.contains_key(header::ORIGIN) {
        return Err(Code::Forbidden);
    }
    Ok(ws
        .max_message_size(MAX_UPLINK)
        .max_frame_size(MAX_UPLINK)
        .on_upgrade(move |socket| serve(app, socket, ticket)))
}

/// Undoes everything a connection has, however it ends.
struct Guard {
    app: Arc<App>,
    id: InstanceId,
    conn: ConnId,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.app.release_lease(self.id, self.conn);
        self.app.hub.leave(self.id, self.conn);
        self.app.unregister(self.conn);
    }
}

struct Client {
    app: Arc<App>,
    user: User,
    id: InstanceId,
    conn: ConnId,
    preview: bool,
    queue: Arc<ClientQueue>,
    jobs: mpsc::Sender<(u16, Job)>,
}

async fn serve(app: Arc<App>, mut socket: WebSocket, ticket: Ticket) {
    let hello = match timeout(HELLO_TIMEOUT, socket.recv()).await {
        Ok(Some(Ok(Message::Binary(m)))) => protocol::decode(&m),
        Ok(None | Some(Err(_))) => return,
        _ => Err(protocol::Malformed),
    };
    let hello = match hello {
        Ok(Up::Hello(hello)) => Ok(hello),
        Ok(Up::HelloOther(_)) => Err(Code::ProtocolVersion),
        _ => return close(&mut socket, CLOSE_PROTOCOL).await,
    };
    let opened = match hello {
        Ok(hello) => open(&app, &ticket, hello).await,
        Err(code) => Err(code),
    };
    let (client, guard, first, jobs) = match opened {
        Ok(opened) => opened,
        Err(result) => {
            let refusal = protocol::server_hello(&ServerHello {
                result,
                lease: false,
                preset: Preset::Standard,
                encoder: EncoderMode::Auto,
                width: 0,
                height: 0,
            });
            if socket.send(Message::Binary(refusal)).await.is_ok() {
                close(&mut socket, CLOSE_POLICY).await;
            }
            return;
        }
    };

    let (mut sink, mut stream) = socket.split();
    let queue = client.queue.clone();
    let mut writer = tokio::spawn(async move { write(&mut sink, first, &queue).await });
    let job_worker = tokio::spawn(run_jobs(
        client.app.clone(),
        client.user.clone(),
        client.id,
        client.conn,
        client.queue.clone(),
        jobs,
    ));

    let code = loop {
        let received = tokio::select! {
            biased;
            () = client.queue.closed() => break CLOSE_POLICY, // the first reason is kept
            _ = &mut writer => break CLOSE_AWAY,
            r = timeout(IDLE_TIMEOUT, stream.next()) => r,
        };
        match received {
            Err(_) => break CLOSE_AWAY,
            Ok(None | Some(Ok(Message::Close(_)))) => break CLOSE_AWAY,
            // Oversized or broken frames; for a lost connection the code does not matter.
            Ok(Some(Err(_))) => break CLOSE_PROTOCOL,
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            Ok(Some(Ok(Message::Text(_)))) => break CLOSE_PROTOCOL,
            Ok(Some(Ok(Message::Binary(m)))) => match protocol::decode(&m) {
                Ok(up) => client.handle(up),
                Err(protocol::Malformed) => break CLOSE_PROTOCOL,
            },
        }
    };
    client.queue.close(code);
    drop(guard);
    job_worker.abort();
    if !writer.is_finished() && timeout(CLOSE_TIMEOUT, &mut writer).await.is_err() {
        writer.abort();
    }
}

async fn close(socket: &mut WebSocket, code: u16) {
    let frame = CloseFrame { code, reason: "".into() };
    let _ = timeout(CLOSE_TIMEOUT, socket.send(Message::Close(Some(frame)))).await;
}

async fn write(sink: &mut SplitSink<WebSocket, Message>, first: Bytes, queue: &ClientQueue) {
    let mut next = Out::Message(first);
    loop {
        let (message, last) = match next {
            Out::Message(bytes) => (Message::Binary(bytes), false),
            Out::Close(code) => {
                (Message::Close(Some(CloseFrame { code, reason: "".into() })), true)
            }
        };
        if sink.send(message).await.is_err() || last {
            return;
        }
        next = queue.next().await;
    }
}

type Opened = (Client, Guard, Bytes, mpsc::Receiver<(u16, Job)>);

/// Checks the user's rights as they are now and joins the stream.
async fn open(app: &Arc<App>, ticket: &Ticket, hello: Hello) -> Result<Opened, Code> {
    let (id, login_id) = (ticket.instance, ticket.login_id);
    let queue = Arc::new(ClientQueue::default());
    let conn = app.register(ticket.user_id, login_id, id, queue.clone());
    let guard = Guard { app: app.clone(), id, conn };

    let user = app.db.call(move |c| db::login_user(c, login_id, db::now())).await?;
    let user = user.ok_or(Code::Unauthorized)?;
    app.authorize(&user, id, Need::View)?;
    let (target, width, height) = app.ld.target(id).ok_or(Code::InstanceNotRunning)?;
    let preview = hello.mode == Mode::Preview;
    let quality = (!preview).then_some((hello.preset, hello.encoder));
    let joined = app.hub.join(id, conn, queue.clone(), target, quality).await?;
    let lease = hello.mode == Mode::Control && app.request_lease(&user, id, conn, &queue).is_ok();
    if app.macros.is_running(id) {
        queue.push_control(protocol::status(Code::MacroRunning, 0));
    }
    // A list opens many previews again and again, which would bury the rest of the log.
    if !preview {
        app.audit(Some(&user.username), "ws.open", Some(id.to_string()), true);
    }

    let (width, height) = joined.size.unwrap_or((width, height));
    let first = protocol::server_hello(&ServerHello {
        result: Code::Ok,
        lease,
        preset: joined.preset,
        encoder: joined.encoder,
        width,
        height,
    });
    let (jobs, receiver) = mpsc::channel(MAX_JOBS);
    let client = Client { app: app.clone(), user, id, conn, preview, queue, jobs };
    Ok((client, guard, first, receiver))
}

impl Client {
    fn authorize(&self, need: Need) -> Result<(), Code> {
        self.app.authorize(&self.user, self.id, need)
    }

    fn take_control(&self) -> Result<(), Code> {
        self.app.take_control(&self.user, self.id, self.conn, &self.queue)
    }

    fn input(&self, cmd: InputCmd) {
        let begins = match &cmd {
            InputCmd::Touch { act, .. } => *act == TouchAct::Down,
            InputCmd::Key { down, .. } => *down,
            _ => true,
        };
        if begins && let Err(code) = self.take_control() {
            self.queue.push_control(protocol::status(code, 0));
        }
        if self.authorize(Need::Lease(Some(self.conn))).is_ok()
            && let Some(lease) = self.app.leases.holder(self.id)
            && lease.conn == self.conn
        {
            self.app.leases.touch(self.id, Instant::now());
            let touches = matches!(cmd, InputCmd::Touch { act: TouchAct::Down, .. });
            if touches && !lease.input.can_touch() && !self.app.macros.is_running(self.id) {
                self.queue.push_control(protocol::status(Code::ActionUnsupported, 0));
            }
            self.app.macros.deliver(self.id, cmd, &lease.input);
        }
    }

    fn job(&self, req_id: u16, job: Job) {
        let allowed = match job {
            Job::Action(_) => self.take_control(),
            Job::PlayMacro(_) => self.authorize(Need::Operate),
            Job::StopMacro => self.authorize(Need::StopMacro),
        };
        match allowed {
            Ok(()) => {
                self.app.leases.touch(self.id, Instant::now());
                if self.jobs.try_send((req_id, job)).is_err() {
                    self.action_result(req_id, Code::RateLimited);
                }
            }
            Err(code) => self.action_result(req_id, code),
        }
    }

    fn action_result(&self, req_id: u16, result: Code) {
        self.queue.push_control(protocol::action_result(req_id, result));
    }

    fn handle(&self, up: Up) {
        match up {
            // Not counted as a viewer, so it may not act as one.
            up if self.preview && !matches!(up, Up::KeyframeRequest | Up::Ping(_)) => {}
            Up::Touch { act, pointer, x, y, pressure: _ } => {
                self.input(InputCmd::Touch { act, pointer, x, y });
            }
            // Of clients from before scrolling became a finger that glides.
            Up::Scroll { .. } => {}
            Up::Key { down, scancode } => self.input(InputCmd::Key { down, scancode }),
            Up::Text(text) => self.input(InputCmd::Text(text)),
            Up::Quality { preset, encoder } => {
                let allowed = match self.user.role {
                    Role::Admin => Ok(()),
                    _ => self.take_control(),
                };
                match allowed {
                    Ok(()) => self.app.hub.set_quality(self.id, preset, encoder),
                    Err(code) => self.queue.push_control(protocol::status(code, 0)),
                }
            }
            // A second Hello changes nothing.
            Up::Hello(_) | Up::HelloOther(_) => {}
            Up::KeyframeRequest => self.app.hub.request_keyframe(self.id),
            Up::Ping(time) => self.queue.push_control(protocol::pong(time)),
            Up::LeaseRequest => {
                // The client learns the outcome from the Status message.
                let _ = self.app.request_lease(&self.user, self.id, self.conn, &self.queue);
            }
            Up::LeaseRelease => self.app.release_lease(self.id, self.conn),
            Up::Action { req_id, action } => self.job(req_id, Job::Action(action)),
            Up::MacroRun { req_id, name } => self.job(req_id, Job::PlayMacro(name)),
            Up::MacroStop { req_id } => {
                // At once if it plays; a start that is still waiting is stopped in its turn.
                if self.authorize(Need::StopMacro).is_ok() {
                    self.app.macros.stop(|id, _| id == self.id);
                }
                self.job(req_id, Job::StopMacro);
            }
        }
    }
}

/// What a client asks for with a request number, answered by ActionResult.
enum Job {
    Action(Action),
    PlayMacro(String),
    StopMacro,
}

/// Runs jobs one after the other, so that Back, Back, Home arrive in that order.
async fn run_jobs(
    app: Arc<App>,
    user: User,
    id: InstanceId,
    conn: ConnId,
    queue: Arc<ClientQueue>,
    mut jobs: mpsc::Receiver<(u16, Job)>,
) {
    while let Some((req_id, job)) = jobs.recv().await {
        // The rights may have changed while the job was waiting.
        let need = match job {
            Job::Action(_) => Need::Lease(Some(conn)),
            Job::PlayMacro(_) => Need::Operate,
            Job::StopMacro => Need::StopMacro,
        };
        let result = match app.authorize(&user, id, need) {
            Ok(()) => match job {
                Job::Action(action) => app.ld.action(id, action).await,
                Job::PlayMacro(name) => macros::start(&app, &user, id, &name, 1).await,
                Job::StopMacro => {
                    app.macros.stop(|other, _| other == id);
                    Ok(())
                }
            },
            Err(code) => Err(code),
        };
        queue.push_control(protocol::action_result(req_id, result.err().unwrap_or(Code::Ok)));
    }
}
