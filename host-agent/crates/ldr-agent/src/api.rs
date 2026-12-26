//! REST endpoints of `protocol/openapi.json`, the static web app and the security headers.
use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};

use anyhow::Context;
use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, Query, Request, State,
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, delete, get, post, put},
};
use bytes::Bytes;
use ldr_media::EncoderKind;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sysinfo::System;
use tokio::sync::Semaphore;
use tower_http::services::{ServeDir, ServeFile};

use crate::{
    app::{App, ENCODERS, Need, encoder_mode},
    auth,
    config::{AppMode, Config},
    db::{self, NewUser, Refresh, Role, TokenKind, User},
    error::Code,
    ldplayer::{
        InstanceId, InstanceState, Profile,
        console::valid_package,
        files,
        groups::{self, Group},
        notifications::Notification,
    },
    macros, ws,
};

const COOKIE: &str = "ldr_session";
const THUMBNAIL_WIDTH: u32 = 320;
const THUMBNAIL_AGE: Duration = Duration::from_secs(2);

type AppState = State<Arc<App>>;
type Reply<T = StatusCode> = Result<T, Code>;

pub fn router(app: Arc<App>) -> Router {
    let index = ServeFile::new(app.cfg.web_dir.join("index.html"));
    let api = Router::new()
        .route("/auth/login", post(login))
        .route("/auth/refresh", post(refresh))
        .route("/auth/logout", post(logout))
        .route("/auth/me", get(me))
        .route("/auth/password", post(change_password))
        .route("/instances", get(instances))
        .route("/instances/{id}/launch", post(launch))
        .route("/instances/{id}/quit", post(quit))
        .route("/instances/{id}/reboot", post(reboot))
        .route("/instances/{id}/thumbnail", get(thumbnail))
        .route("/instances/{id}/notifications", get(notifications))
        .route("/instances/{id}/macros", get(macro_list))
        .route("/instances/{id}/macros/run", post(macro_run))
        .route("/instances/{id}/macros/stop", post(macro_stop))
        .route("/instances/{id}/apps/run", post(app_run))
        .route("/instances/{id}/apps/kill", post(app_kill))
        .route("/groups", get(groups).put(set_groups))
        .route("/sessions", get(sessions))
        .route("/sessions/leases/{id}", delete(revoke_lease))
        .route("/ws-ticket", post(ws_ticket))
        .route("/system/metrics", get(metrics))
        .route("/settings", get(settings).put(set_settings))
        .route("/users", get(users).post(create_user))
        .route("/users/{id}", delete(delete_user))
        .route("/users/{id}/instances", put(set_instances))
        .route("/audit", get(audit))
        .route("/openapi.json", get(openapi));
    Router::new()
        .nest("/api/v1", api)
        .route("/ws/{id}", get(ws::upgrade))
        .route("/api/{*rest}", any(not_found))
        .method_not_allowed_fallback(not_found)
        .fallback_service(ServeDir::new(&app.cfg.web_dir).fallback(index))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

async fn not_found() -> Code {
    Code::NotFound
}

async fn openapi() -> impl IntoResponse {
    let json = include_str!("../../../../protocol/openapi.json");
    ([(header::CONTENT_TYPE, "application/json")], json)
}

// ---- Request checks and response headers ----

/// An Origin, where there is one, must be ours.
pub fn check_origin(cfg: &Config, headers: &HeaderMap) -> Result<(), Code> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let known = cfg.allowed_origins.iter().any(|o| o.as_bytes() == origin.as_bytes());
    if known { Ok(()) } else { Err(Code::Forbidden) }
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// CSRF: requests that change something need a matching Origin if they rely on the cookie.
fn check_csrf(cfg: &Config, method: &Method, headers: &HeaderMap) -> Result<(), Code> {
    if matches!(*method, Method::GET | Method::HEAD) {
        return Ok(());
    }
    check_origin(cfg, headers)?;
    let by_cookie = cookie(headers).is_some() && !headers.contains_key(header::AUTHORIZATION);
    if by_cookie && !headers.contains_key(header::ORIGIN) {
        return Err(Code::Forbidden);
    }
    Ok(())
}

fn csp(cfg: &Config) -> String {
    // Not every browser counts ws: as 'self'.
    let sockets: String =
        cfg.allowed_origins.iter().map(|o| format!(" {}", o.replacen("http", "ws", 1))).collect();
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
         media-src blob:; \
         connect-src 'self'{sockets}; worker-src 'self'; base-uri 'self'; form-action 'self'; \
         frame-ancestors 'none'"
    )
}

async fn guard(State(app): AppState, request: Request, next: Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let mut response = match check_csrf(&app.cfg, request.method(), request.headers()) {
        Ok(()) => next.run(request).await,
        Err(code) => code.into_response(),
    };
    let headers = response.headers_mut();
    let mut set = |name, value: &'static str| {
        headers.insert(name, HeaderValue::from_static(value));
    };
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::X_FRAME_OPTIONS, "DENY");
    set(header::REFERRER_POLICY, "no-referrer");
    set(header::CACHE_CONTROL, if is_api { "no-store" } else { "no-cache" });
    if app.cfg.app_mode == AppMode::Remote {
        set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    if let Ok(csp) = HeaderValue::from_str(&csp(&app.cfg)) {
        headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    }
    response
}

/// The address behind the local proxy, or the peer itself. Only a loopback peer is believed.
fn client_ip(peer: IpAddr, headers: &HeaderMap) -> IpAddr {
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
    if peer.is_loopback() { forwarded.unwrap_or(peer) } else { peer }
}

/// JSON body; anything wrong with it is BAD_REQUEST, also when it takes too long: the caller's
/// rights were read before it.
struct Body<T>(T);

const BODY_TIMEOUT: Duration = Duration::from_secs(10);

impl<T: DeserializeOwned> FromRequest<Arc<App>> for Body<T> {
    type Rejection = Code;
    async fn from_request(request: Request, state: &Arc<App>) -> Result<Self, Code> {
        let body = tokio::time::timeout(BODY_TIMEOUT, Json::from_request(request, state));
        let Json(value) =
            body.await.map_err(|_| Code::BadRequest)?.map_err(|_| Code::BadRequest)?;
        Ok(Body(value))
    }
}

/// The logged-in user, read from the database on every request.
struct Caller {
    user: User,
    login_id: i64,
    web: bool,
}

impl FromRequestParts<Arc<App>> for Caller {
    type Rejection = Code;
    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Code> {
        let bearer = parts.headers.get(header::AUTHORIZATION);
        let (token, kind) = match bearer {
            Some(value) => {
                let token = value.to_str().ok().and_then(|v| v.strip_prefix("Bearer "));
                (token, TokenKind::Access)
            }
            None => (cookie(&parts.headers), TokenKind::Session),
        };
        let hash = auth::token_hash(token.ok_or(Code::Unauthorized)?);
        let found = app.db.call(move |c| db::authenticate(c, &hash, kind, db::now())).await?;
        let (user, login_id) = found.ok_or(Code::Unauthorized)?;
        Ok(Self { user, login_id, web: kind == TokenKind::Session })
    }
}

impl Caller {
    fn admin(&self) -> Result<(), Code> {
        if self.user.role == Role::Admin { Ok(()) } else { Err(Code::Forbidden) }
    }
}

/// Writes the outcome of an instance command to the audit log.
fn audited(
    app: &App,
    caller: &Caller,
    action: &'static str,
    target: String,
    result: Result<(), Code>,
) -> Reply {
    app.audit(Some(&caller.user.username), action, Some(target), result.is_ok());
    result.map(|()| StatusCode::ACCEPTED)
}

// ---- Login ----

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum ClientKind {
    Web,
    Android,
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
    totp: Option<String>,
    client: ClientKind,
    /// Web only: stay signed in for `REMEMBER_SECS`.
    #[serde(default)]
    remember: bool,
}

async fn login(
    State(app): AppState,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Body(request): Body<LoginRequest>,
) -> Reply<Response> {
    let web = request.client == ClientKind::Web;
    if web && !headers.contains_key(header::ORIGIN) {
        return Err(Code::Forbidden);
    }
    if !auth::valid_username(&request.username) {
        return Err(Code::Unauthorized);
    }
    let ip = client_ip(peer.ip(), &headers);
    app.limiter.attempt(&request.username, ip, Instant::now())?;

    let name = request.username.clone();
    let found = app.db.call(move |c| db::credentials(c, &name)).await?;
    let hash = found.as_ref().map(|c| c.password_hash.clone());
    let checked = auth::verify_password(request.password, hash).await;
    // Nothing was guessed when the password was not checked.
    let password_ok = checked.inspect_err(|_| app.limiter.undo(&request.username, ip))?;
    // An unknown name may be a password typed into the wrong field, so it is not logged.
    let known = found.as_ref().map(|c| c.username.clone());
    let refuse = || {
        app.audit(known.as_deref(), "login", None, false);
        Err(Code::Unauthorized)
    };
    let Some(user) = found.filter(|_| password_ok) else {
        return refuse();
    };
    if let Some(secret) = &user.totp_secret {
        let Some(code) = request.totp.filter(|t| !t.is_empty()) else {
            app.limiter.undo(&request.username, ip);
            return Err(Code::TotpRequired);
        };
        let Some(step) = auth::totp_step(&user.username, secret, &code, db::now())? else {
            return refuse();
        };
        let user_id = user.user_id;
        if !app.db.call(move |c| db::use_totp_step(c, user_id, step)).await? {
            return refuse();
        }
    } else if user.role == Role::Admin {
        tracing::error!("admin {} has no TOTP secret and cannot log in", user.username);
        return refuse();
    }
    app.limiter.clear(&request.username, ip);

    let now = db::now();
    let (first, second) = (auth::new_token(), auth::new_token());
    let session_secs = if request.remember { auth::REMEMBER_SECS } else { auth::SESSION_SECS };
    let tokens = if web {
        let row = auth::token_row(&first, TokenKind::Session, now);
        vec![db::TokenRow { expires_at: now + session_secs, ..row }]
    } else {
        vec![
            auth::token_row(&first, TokenKind::Access, now),
            auth::token_row(&second, TokenKind::Refresh, now),
        ]
    };
    let user_id = user.user_id;
    let user = app.db.call(move |c| db::start_login(c, user_id, &tokens)).await?;
    let user = user.ok_or(Code::Unauthorized)?;
    app.audit(Some(&user.username), "login", None, true);
    if web {
        let cookie = session_cookie(&first, session_secs, &headers);
        Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "user": user }))).into_response())
    } else {
        let mut body = token_response(&first, &second);
        body["user"] = json!(user);
        Ok(Json(body).into_response())
    }
}

/// Browsers accept Secure cookies on http://localhost, but not on another http address. Only pages
/// at a Tailscale address go without: the network encrypts those itself.
fn session_cookie(value: &str, max_age: i64, headers: &HeaderMap) -> String {
    let secure = if from_tailscale_http(headers) { "" } else { " Secure;" };
    format!("{COOKIE}={value}; Path=/; Max-Age={max_age}; HttpOnly;{secure} SameSite=Strict")
}

/// True for a page at http://100.64.0.0/10, the range that Tailscale gives out.
fn from_tailscale_http(headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok()?.strip_prefix("http://")?.split(':').next()?.parse().ok())
        .is_some_and(|ip: Ipv4Addr| ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64)
}

fn token_response(access: &str, refresh: &str) -> serde_json::Value {
    json!({ "access_token": access, "refresh_token": refresh, "expires_in": auth::ACCESS_SECS })
}

#[derive(Deserialize)]
struct RefreshRequest {
    refresh_token: String,
}

async fn refresh(
    State(app): AppState,
    Body(request): Body<RefreshRequest>,
) -> Reply<Json<serde_json::Value>> {
    let now = db::now();
    let old = auth::token_hash(&request.refresh_token);
    let (access, refresh) = (auth::new_token(), auth::new_token());
    let new = [
        auth::token_row(&access, TokenKind::Access, now),
        auth::token_row(&refresh, TokenKind::Refresh, now),
    ];
    match app.db.call(move |c| db::refresh(c, &old, &new, now)).await? {
        Refresh::Rotated => Ok(Json(token_response(&access, &refresh))),
        Refresh::Reused { login_id, username } => {
            app.close_login(login_id);
            app.audit(Some(&username), "refresh.reuse", None, false);
            Err(Code::Unauthorized)
        }
        Refresh::Unknown => Err(Code::Unauthorized),
    }
}

async fn logout(State(app): AppState, headers: HeaderMap, caller: Caller) -> Reply<Response> {
    let login_id = caller.login_id;
    app.db.call(move |c| db::end_login(c, login_id)).await?;
    app.close_login(login_id);
    app.audit(Some(&caller.user.username), "logout", None, true);
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, session_cookie("", 0, &headers))])
        .into_response())
}

async fn me(caller: Caller) -> Json<User> {
    Json(caller.user)
}

#[derive(Deserialize)]
struct PasswordRequest {
    current: String,
    new: String,
}

/// FORBIDDEN when the current password is wrong: UNAUTHORIZED would mean that the login is over.
async fn change_password(
    State(app): AppState,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    caller: Caller,
    Body(request): Body<PasswordRequest>,
) -> Reply {
    if !auth::valid_new_password(&request.new) {
        return Err(Code::BadRequest);
    }
    let (name, ip) = (caller.user.username, client_ip(peer.ip(), &headers));
    // Guessing here counts like guessing at the login.
    app.limiter.attempt(&name, ip, Instant::now())?;
    let lookup = name.clone();
    let found = app.db.call(move |c| db::credentials(c, &lookup)).await?;
    let checked = auth::verify_password(request.current, found.map(|c| c.password_hash)).await;
    if !checked.inspect_err(|_| app.limiter.undo(&name, ip))? {
        app.audit(Some(&name), "password.change", None, false);
        return Err(Code::Forbidden);
    }
    app.limiter.clear(&name, ip);
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&request.new));
    let hash = hash.await.context("argon2 task")??;
    let (user_id, login_id) = (caller.user.id, caller.login_id);
    let ended = app.db.call(move |c| db::change_password(c, user_id, &hash, login_id)).await?;
    ended.into_iter().for_each(|login| app.close_login(login));
    app.audit(Some(&name), "password.change", None, true);
    Ok(StatusCode::NO_CONTENT)
}

// ---- Instances ----

#[derive(Serialize)]
struct InstanceView {
    id: String,
    profile: Profile,
    index: u16,
    name: String,
    state: InstanceState,
    width: u16,
    height: u16,
    viewers: usize,
    streaming: bool,
    lease_user: Option<String>,
    macro_name: Option<String>,
    /// Which time the macro is playing, and how often it was asked to.
    macro_lap: Option<u32>,
    macro_times: Option<u32>,
    /// How many; null when it is not known.
    notifications: Option<usize>,
}

async fn instances(State(app): AppState, caller: Caller) -> Json<Vec<InstanceView>> {
    let streams = app.hub.info();
    let visible = app
        .ld
        .list()
        .into_iter()
        .filter(|(id, ..)| app.authorize(&caller.user, *id, Need::View).is_ok())
        .map(|(id, row, state)| (id, row, state, app.macros.progress(id)))
        .map(|(id, row, state, playing)| InstanceView {
            id: id.to_string(),
            profile: id.profile,
            index: id.index,
            name: row.name,
            state,
            width: row.width,
            height: row.height,
            viewers: streams.get(&id).map_or(0, |s| s.viewers),
            streaming: streams.get(&id).is_some_and(|s| s.encoder.is_some()),
            lease_user: app.leases.holder(id).map(|l| l.username),
            macro_lap: playing.as_ref().map(|p| p.lap),
            macro_times: playing.as_ref().map(|p| p.times),
            macro_name: playing.map(|p| p.name),
            notifications: app
                .notifications(id)
                .filter(|_| state == InstanceState::Running)
                .map(|list| list.len()),
        });
    Json(visible.collect())
}

/// Parses the id in the path and checks the caller's rights to it.
fn allowed(app: &App, caller: &Caller, id: &str, need: Need) -> Result<InstanceId, Code> {
    let id = id.parse()?;
    app.authorize(&caller.user, id, need)?;
    Ok(id)
}

async fn launch(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    let id = allowed(&app, &caller, &id, Need::Operate)?;
    app.ld.launch(id);
    audited(&app, &caller, "instance.launch", id.to_string(), Ok(()))
}

async fn quit(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    let id = allowed(&app, &caller, &id, Need::Operate)?;
    let result = app.ld.quit(id).await;
    audited(&app, &caller, "instance.quit", id.to_string(), result)
}

async fn reboot(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    let id = allowed(&app, &caller, &id, Need::Operate)?;
    app.ld.target(id).ok_or(Code::InstanceNotRunning)?;
    let result = app.ld.reboot(id).await;
    audited(&app, &caller, "instance.reboot", id.to_string(), result)
}

async fn thumbnail(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
) -> Reply<impl IntoResponse> {
    let id = allowed(&app, &caller, &id, Need::View)?;
    let (target, ..) = app.ld.target(id).ok_or(Code::InstanceNotRunning)?;
    let slots: Arc<Semaphore> = app.thumbnail_slots.clone();
    // The permit goes into the blocking task: it stays taken if the client gives up.
    let permit = slots.acquire_owned().await.context("thumbnail slots")?;
    let jpeg = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let cache = || app.thumbnails.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, jpeg)) = cache().get(&id)
            && at.elapsed() < THUMBNAIL_AGE
        {
            return Ok(jpeg.clone());
        }
        let jpeg = Bytes::from(app.media.thumbnail(target, THUMBNAIL_WIDTH).map_err(|e| {
            tracing::warn!("thumbnail of {id}: {e:#}");
            Code::CaptureFailed
        })?);
        cache().insert(id, (Instant::now(), jpeg.clone()));
        Ok::<_, Code>(jpeg)
    })
    .await
    .context("thumbnail task")??;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], jpeg))
}

async fn notifications(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
) -> Reply<Json<Vec<Notification>>> {
    let id = allowed(&app, &caller, &id, Need::ReadNotifications)?;
    app.ld.target(id).ok_or(Code::InstanceNotRunning)?;
    app.notifications(id).map(Json).ok_or(Code::ActionUnsupported)
}

async fn list_macros(app: &App, id: InstanceId) -> Reply<Vec<files::Macro>> {
    let root = app.ld.root(id)?.to_owned();
    let list = tokio::task::spawn_blocking(move || files::list_macros(&root)).await;
    Ok(list.context("macro list task")?)
}

async fn macro_list(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
) -> Reply<Json<Vec<files::Macro>>> {
    let id = allowed(&app, &caller, &id, Need::View)?;
    Ok(Json(list_macros(&app, id).await?))
}

#[derive(Deserialize)]
struct MacroRun {
    name: String,
    #[serde(default = "once")]
    times: u32,
}

fn once() -> u32 {
    1
}

async fn macro_run(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
    Body(request): Body<MacroRun>,
) -> Reply {
    // An endless macro would outlive rights that were lost while the body was on its way.
    let login_id = caller.login_id;
    let user = app.db.call(move |c| db::login_user(c, login_id, db::now())).await?;
    let caller = Caller { user: user.ok_or(Code::Unauthorized)?, ..caller };
    let id = allowed(&app, &caller, &id, Need::Operate)?;
    macros::start(&app, &caller.user, id, &request.name, request.times).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn macro_stop(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    let id = allowed(&app, &caller, &id, Need::StopMacro)?;
    app.macros.stop(|other, _| other == id);
    Ok(StatusCode::ACCEPTED)
}

// ---- Groups: every user arranges the instances for themselves ----

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum GroupSource {
    /// Follow LDMultiPlayer.
    LdMulti,
    Own,
}

#[derive(Serialize)]
struct Groups {
    source: GroupSource,
    /// Null when LDMultiPlayer has no groups file.
    ldmulti: Option<Vec<Group>>,
    own: Vec<Group>,
}

#[derive(Deserialize)]
struct GroupsRequest {
    source: GroupSource,
    own: Vec<Group>,
}

async fn groups(State(app): AppState, caller: Caller) -> Reply<Json<Groups>> {
    let user_id = caller.user.id;
    let stored = app.db.call(move |c| db::groups(c, user_id)).await?;
    let (source, own) = match stored {
        None => (GroupSource::LdMulti, Vec::new()),
        Some((source, own)) => (
            if source == "own" { GroupSource::Own } else { GroupSource::LdMulti },
            serde_json::from_str(&own).context("stored groups")?,
        ),
    };
    let roots = [app.cfg.ld9_path.clone(), app.cfg.ld14_path.clone()];
    let read = move || groups::read_ldmulti(roots.iter().flatten().map(|p| p.as_path()));
    let ldmulti = tokio::task::spawn_blocking(read).await.context("groups task")?;
    // Names of groups the caller has no part in stay private.
    let visible = |groups: Vec<Group>| -> Vec<Group> {
        let sees = |id: &String| {
            id.parse().is_ok_and(|id| app.authorize(&caller.user, id, Need::View).is_ok())
        };
        let mut groups = groups;
        groups.iter_mut().for_each(|g| g.instances.retain(sees));
        groups
    };
    let ldmulti = ldmulti.map(|groups| {
        let mut groups = visible(groups);
        groups.retain(|g| !g.instances.is_empty());
        groups
    });
    Ok(Json(Groups { source, ldmulti, own: visible(own) }))
}

async fn set_groups(
    State(app): AppState,
    caller: Caller,
    Body(request): Body<GroupsRequest>,
) -> Reply {
    if !groups::valid(&request.own) {
        return Err(Code::BadRequest);
    }
    let source = match request.source {
        GroupSource::LdMulti => "ldmulti",
        GroupSource::Own => "own",
    };
    let own = serde_json::to_string(&request.own).context("groups")?;
    app.db.call(move |c| db::set_groups(c, caller.user.id, source, &own)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AppRequest {
    package: String,
}

async fn app_run(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
    Body(request): Body<AppRequest>,
) -> Reply {
    app_command(&app, &caller, &id, &request.package, "runapp", "app.run").await
}

async fn app_kill(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
    Body(request): Body<AppRequest>,
) -> Reply {
    app_command(&app, &caller, &id, &request.package, "killapp", "app.kill").await
}

async fn app_command(
    app: &App,
    caller: &Caller,
    id: &str,
    package: &str,
    command: &str,
    action: &'static str,
) -> Reply {
    let id = allowed(app, caller, id, Need::Lease(None))?;
    if !valid_package(package) {
        return Err(Code::BadRequest);
    }
    app.leases.touch(id, Instant::now());
    let result = app.ld.command(id, command, &["--packagename", package]).await;
    audited(app, caller, action, format!("{id} {package}"), result)
}

// ---- Sessions ----

#[derive(Serialize)]
struct Slot {
    instance_id: String,
    viewers: usize,
    lease_user: Option<String>,
    fps: u16,
    bitrate_kbps: u32,
    encoder: Option<&'static str>,
}

#[derive(Serialize)]
struct Sessions {
    slots: Vec<Slot>,
}

async fn sessions(State(app): AppState, caller: Caller) -> Json<Sessions> {
    let mut streams: Vec<_> = app.hub.info().into_iter().filter(|(_, s)| s.viewers > 0).collect();
    streams.sort_by_key(|(id, _)| *id);
    streams.retain(|(id, _)| app.authorize(&caller.user, *id, Need::View).is_ok());
    let slots = streams
        .into_iter()
        .map(|(id, s)| Slot {
            instance_id: id.to_string(),
            viewers: s.viewers,
            lease_user: app.leases.holder(id).map(|l| l.username),
            fps: s.fps,
            bitrate_kbps: s.bitrate_kbps,
            encoder: s.encoder.map(|e| match e {
                EncoderKind::Cpu => "cpu",
                EncoderKind::Gpu => "gpu",
                EncoderKind::Android => "android",
            }),
        })
        .collect();
    Json(Sessions { slots })
}

async fn revoke_lease(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    caller.admin()?;
    let id = allowed(&app, &caller, &id, Need::View)?;
    let lease = app.leases.revoke(id).ok_or(Code::NotFound)?;
    app.lease_ended(id, &lease);
    app.audit(Some(&caller.user.username), "lease.revoke", Some(id.to_string()), true);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TicketRequest {
    instance_id: String,
}

async fn ws_ticket(
    State(app): AppState,
    caller: Caller,
    Body(request): Body<TicketRequest>,
) -> Reply<Json<serde_json::Value>> {
    let instance = allowed(&app, &caller, &request.instance_id, Need::View)?;
    let ticket = auth::Ticket {
        user_id: caller.user.id,
        login_id: caller.login_id,
        instance,
        web: caller.web,
    };
    let ticket = app.tickets.issue(ticket, Instant::now());
    Ok(Json(json!({ "ticket": ticket, "expires_in": auth::TICKET_SECS })))
}

// ---- System ----

#[derive(Clone, Default, Serialize)]
pub struct Metrics {
    cpu_percent: f32,
    ram_used_mb: u64,
    ram_total_mb: u64,
    vram_used_mb: Option<u64>,
    vram_total_mb: Option<u64>,
}

async fn metrics(State(app): AppState, _caller: Caller) -> Json<Metrics> {
    Json(app.metrics.lock().unwrap_or_else(PoisonError::into_inner).clone())
}

/// CPU load is a difference between two samples, so it is measured all the time.
pub async fn metrics_loop(app: &App) {
    const MB: u64 = 1024 * 1024;
    let mut system = match System::new() {
        Ok(system) => system,
        Err(e) => return tracing::error!("no system metrics: {e}"),
    };
    loop {
        let media = app.media.clone();
        let sample = tokio::task::spawn_blocking(move || {
            system.refresh_cpu_usage();
            system.refresh_memory();
            let vram = media.gpu_memory_mb();
            let metrics = Metrics {
                cpu_percent: system.global_cpu_usage(),
                ram_used_mb: system.used_memory() / MB,
                ram_total_mb: system.total_memory() / MB,
                vram_used_mb: vram.map(|(used, _)| used),
                vram_total_mb: vram.map(|(_, total)| total),
            };
            (system, metrics)
        });
        let Ok((returned, metrics)) = sample.await else { return };
        system = returned;
        *app.metrics.lock().unwrap_or_else(PoisonError::into_inner) = metrics;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---- Settings, users and audit (admin) ----

#[derive(Deserialize, Serialize)]
struct Settings {
    encoder: String,
    /// Instances whose picture comes straight from Android. Left as it is when missing.
    android: Option<Vec<String>>,
}

async fn settings(State(app): AppState, caller: Caller) -> Reply<Json<Settings>> {
    caller.admin()?;
    let mode = app.hub.encoder();
    let name = ENCODERS.iter().find(|(_, m)| *m == mode).map_or("cpu", |(name, _)| name);
    let android = app.hub.android().iter().map(ToString::to_string).collect();
    Ok(Json(Settings { encoder: name.to_owned(), android: Some(android) }))
}

async fn set_settings(
    State(app): AppState,
    caller: Caller,
    Body(Settings { encoder, android }): Body<Settings>,
) -> Reply {
    caller.admin()?;
    let mode = encoder_mode(&encoder).ok_or(Code::BadRequest)?;
    if let Some(ids) = android {
        let valid = valid_instances(&ids);
        let ids: BTreeSet<InstanceId> = ids.iter().filter_map(|id| id.parse().ok()).collect();
        if !valid {
            return Err(Code::BadRequest);
        }
        if ids != app.hub.android() {
            let list = ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
            let stored = list.clone();
            app.db.call(move |c| db::set_setting(c, "android", &stored)).await?;
            app.audit(Some(&caller.user.username), "settings.android", Some(list), true);
            app.hub.set_android(ids);
            // Those that are being watched go on at once.
            app.follow_windows();
        }
    }
    if mode == app.hub.encoder() {
        return Ok(StatusCode::NO_CONTENT);
    }
    let name = encoder.clone();
    app.db.call(move |c| db::set_setting(c, "encoder", &name)).await?;
    app.hub.set_encoder(mode);
    app.audit(Some(&caller.user.username), "settings.encoder", Some(encoder), true);
    Ok(StatusCode::NO_CONTENT)
}

async fn users(State(app): AppState, caller: Caller) -> Reply<Json<Vec<User>>> {
    caller.admin()?;
    Ok(Json(app.db.call(|c| db::list_users(c)).await?))
}

#[derive(Deserialize)]
struct NewUserRequest {
    username: String,
    password: String,
    role: Role,
    instances: Vec<String>,
}

fn valid_instances(ids: &[String]) -> bool {
    ids.len() <= 1000 && ids.iter().all(|id| id.parse::<InstanceId>().is_ok())
}

async fn create_user(
    State(app): AppState,
    caller: Caller,
    Body(request): Body<NewUserRequest>,
) -> Reply<(StatusCode, Json<User>)> {
    caller.admin()?;
    let NewUserRequest { username, password, role, instances } = request;
    // Admins need TOTP, which only `ldr-agent create-admin` sets up.
    let valid = role != Role::Admin
        && auth::valid_username(&username)
        && auth::valid_new_password(&password)
        && valid_instances(&instances);
    if !valid {
        return Err(Code::BadRequest);
    }
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password)).await;
    let password_hash = hash.context("argon2 task")??;
    let new = NewUser { username, password_hash, role, totp_secret: None, instances };
    let created = app.db.call(move |c| db::create_user(c, &new)).await?;
    let user = created.ok_or(Code::BadRequest)?;
    app.audit(Some(&caller.user.username), "user.create", Some(user.username.clone()), true);
    Ok((StatusCode::CREATED, Json(user)))
}

async fn delete_user(State(app): AppState, caller: Caller, Path(id): Path<String>) -> Reply {
    caller.admin()?;
    let id: i64 = id.parse().map_err(|_| Code::NotFound)?;
    if id == caller.user.id {
        return Err(Code::BadRequest);
    }
    if !app.db.call(move |c| db::delete_user(c, id)).await? {
        return Err(Code::NotFound);
    }
    app.enforce_instances(id, &[]);
    app.audit(Some(&caller.user.username), "user.delete", Some(id.to_string()), true);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct InstanceList {
    instances: Vec<String>,
}

async fn set_instances(
    State(app): AppState,
    caller: Caller,
    Path(id): Path<String>,
    Body(request): Body<InstanceList>,
) -> Reply {
    caller.admin()?;
    let id: i64 = id.parse().map_err(|_| Code::NotFound)?;
    if !valid_instances(&request.instances) {
        return Err(Code::BadRequest);
    }
    let updated = app.db.call(move |c| db::set_instances(c, id, &request.instances)).await?;
    let user = updated.ok_or(Code::NotFound)?;
    if user.role != Role::Admin {
        app.enforce_instances(id, &user.instances);
    }
    app.audit(Some(&caller.user.username), "user.instances", Some(user.username), true);
    Ok(StatusCode::NO_CONTENT)
}

async fn audit(
    State(app): AppState,
    caller: Caller,
    Query(query): Query<HashMap<String, String>>,
) -> Reply<Json<Vec<db::AuditEntry>>> {
    caller.admin()?;
    let limit = match query.get("limit") {
        None => 100,
        Some(s) => s.parse().ok().filter(|n| (1..=500).contains(n)).ok_or(Code::BadRequest)?,
    };
    Ok(Json(app.db.call(move |c| db::latest_audit(c, limit)).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (k.parse().unwrap(), HeaderValue::from_static(v))).collect()
    }

    #[test]
    fn forwarded_addresses_count_only_from_loopback() {
        let h = headers(&[("x-forwarded-for", "6.6.6.6, 100.64.0.7")]);
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(client_ip(ip("127.0.0.1"), &h), ip("100.64.0.7"), "the proxy adds the last one");
        assert_eq!(client_ip(ip("192.168.1.9"), &h), ip("192.168.1.9"));
        assert_eq!(client_ip(ip("127.0.0.1"), &HeaderMap::new()), ip("127.0.0.1"));
    }

    #[test]
    fn csrf_rules() {
        let cfg = Config { allowed_origins: vec!["https://pc".into()], ..Config::default() };
        let check = |m: Method, h: &[_]| check_csrf(&cfg, &m, &headers(h)).is_ok();
        let session = ("cookie", "a=b; ldr_session=x");
        assert!(check(Method::GET, &[session]));
        assert!(check(Method::POST, &[session, ("origin", "https://pc")]));
        assert!(!check(Method::POST, &[session]));
        assert!(!check(Method::DELETE, &[session, ("origin", "https://evil")]));
        assert!(!check(Method::POST, &[("origin", "null")]));
        assert!(check(Method::POST, &[("authorization", "Bearer x")]));
        assert!(!check(Method::POST, &[("authorization", "Bearer x"), ("origin", "https://evil")]));
    }

    #[test]
    fn finds_the_session_cookie_only_by_its_full_name() {
        assert_eq!(cookie(&headers(&[("cookie", "x=1; ldr_session=abc")])), Some("abc"));
        assert_eq!(cookie(&headers(&[("cookie", "ldr_session2=abc")])), None);
    }

    #[test]
    fn only_tailscale_pages_over_http_get_a_cookie_without_secure() {
        let secure = |origin: &'static str| {
            session_cookie("x", 9, &headers(&[("origin", origin)])).contains(" Secure;")
        };
        assert!(!secure("http://100.64.0.1"));
        assert!(!secure("http://100.127.255.254:8088"));
        for origin in [
            "https://100.64.0.1:8088",
            "http://100.63.0.1:8088",
            "http://100.128.0.1:8088",
            "http://100.64.0.1.evil.example",
            "http://192.168.1.5:8088",
            "http://localhost:8088",
        ] {
            assert!(secure(origin), "{origin}");
        }
        assert!(session_cookie("x", 9, &HeaderMap::new()).contains(" Secure;"));
    }

    #[test]
    fn csp_allows_the_socket_of_each_origin() {
        let origins = vec!["http://localhost:8443".into(), "https://pc.ts.net".into()];
        let csp = csp(&Config { allowed_origins: origins, ..Config::default() });
        assert!(csp.contains("connect-src 'self' ws://localhost:8443 wss://pc.ts.net;"), "{csp}");
    }
}
