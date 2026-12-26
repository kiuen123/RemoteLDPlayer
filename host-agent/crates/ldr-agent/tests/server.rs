//! The whole agent over a real loopback socket, with fake LDPlayer and media.
#![cfg(debug_assertions)]
use std::{
    net::SocketAddr,
    sync::{Arc, LazyLock},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use ldr_agent::{
    app::App,
    auth,
    config::Config,
    db::{self, Db, NewUser, Role, TokenKind},
    error::Code,
    fake::{self, FakeConsole, FakeMedia},
};
use ldr_media::{EncoderKind, MediaEvent};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{self, Message, client::IntoClientRequest},
};

const ORIGIN: &str = "http://localhost:8443";
const PASSWORD: &str = "correct horse battery";
static HASH: LazyLock<String> = LazyLock::new(|| auth::hash_password(PASSWORD).unwrap());

struct Server {
    addr: SocketAddr,
    app: Arc<App>,
    media: FakeMedia,
    console: Arc<FakeConsole>,
    http: reqwest::Client,
}

struct Login {
    id: i64,
    token: String,
}

async fn server() -> Server {
    server_with(|_| ()).await
}

async fn server_with(change: impl FnOnce(&mut Config)) -> Server {
    let mut cfg = Config { allowed_origins: vec![ORIGIN.into()], ..Config::default() };
    fake::configure(&mut cfg);
    change(&mut cfg);
    let media = FakeMedia::default();
    let console = Arc::new(FakeConsole::instant());
    // Tests that need touches, macros or notifications turn it on.
    console.adb.store(false, std::sync::atomic::Ordering::Relaxed);
    let db = Db::open_in_memory().unwrap();
    let app = App::new(cfg, db, console.clone(), Arc::new(media.clone()));
    app.ld.refresh().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(ldr_agent::serve(app.clone(), listener, std::future::pending()));
    Server { addr, app, media, console, http: reqwest::Client::new() }
}

impl Server {
    fn add_user(&self, name: &str, role: Role, instances: &[&str], totp: Option<String>) -> i64 {
        let new = NewUser {
            username: name.into(),
            password_hash: HASH.clone(),
            role,
            totp_secret: totp,
            instances: instances.iter().map(|s| (*s).to_owned()).collect(),
        };
        self.app.db.with(|c| db::create_user(c, &new)).unwrap().unwrap().id
    }

    /// A user with an Android access token.
    fn login(&self, name: &str, role: Role, instances: &[&str]) -> Login {
        let id = self.add_user(name, role, instances, None);
        let token = auth::new_token();
        let row = auth::token_row(&token, TokenKind::Access, db::now());
        self.app.db.with(|c| db::start_login(c, id, &[row])).unwrap().unwrap();
        Login { id, token }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    async fn call(
        &self,
        who: &Login,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut r = self.http.request(method, self.url(path)).bearer_auth(&who.token);
        if !body.is_null() {
            r = r.json(&body);
        }
        answer(r).await
    }

    async fn get(&self, who: &Login, path: &str) -> (StatusCode, Value) {
        self.call(who, Method::GET, path, Value::Null).await
    }

    async fn post(&self, who: &Login, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(who, Method::POST, path, body).await
    }

    async fn ticket(&self, who: &Login, instance: &str) -> String {
        let (status, body) =
            self.post(who, "/api/v1/ws-ticket", json!({ "instance_id": instance })).await;
        assert_eq!(status, 200, "{body}");
        body["ticket"].as_str().unwrap().to_owned()
    }

    async fn socket(
        &self,
        instance: &str,
        ticket: &str,
        origin: Option<&str>,
    ) -> Result<Ws, StatusCode> {
        let url = format!("ws://{}/ws/{instance}?ticket={ticket}", self.addr);
        let mut request = url.into_client_request().unwrap();
        if let Some(origin) = origin {
            request.headers_mut().insert("origin", origin.parse().unwrap());
        }
        match connect_async(request).await {
            Ok((socket, _)) => Ok(Ws(socket)),
            Err(tungstenite::Error::Http(r)) => Err(r.status()),
            Err(e) => panic!("{e}"),
        }
    }

    /// Connects and sends Hello.
    async fn open(&self, who: &Login, instance: &str, control: bool) -> Ws {
        self.open_as(who, instance, u8::from(control), 1).await
    }

    /// `mode` 0 views, 1 controls, 2 previews.
    async fn open_as(&self, who: &Login, instance: &str, mode: u8, preset: u8) -> Ws {
        let ticket = self.ticket(who, instance).await;
        let mut ws = self.socket(instance, &ticket, None).await.unwrap();
        ws.send(&[0x15, 0, 1, mode, preset, 0, 5, 0, 2, 0xD0]).await;
        ws
    }

    /// Like `open`, and expects to be let in.
    async fn view(&self, who: &Login, instance: &str) -> Ws {
        let mut ws = self.open(who, instance, false).await;
        assert_eq!(ws.hello().await, (Code::Ok, false));
        ws
    }

    async fn control(&self, who: &Login, instance: &str) -> Ws {
        let mut ws = self.open(who, instance, true).await;
        assert_eq!(ws.hello().await, (Code::Ok, true));
        ws.status(Code::LeaseGranted).await;
        ws
    }

    fn hwnd(&self, instance: &str) -> isize {
        self.app.ld.target(instance.parse().unwrap()).unwrap().0.top_hwnd
    }

    fn frame(&self, instance: &str, key: bool, data: &'static str) {
        let data = Bytes::from_static(data.as_bytes());
        assert!(self.media.emit(self.hwnd(instance), MediaEvent::Frame { pts_us: 5, key, data }));
    }

    fn config(&self, instance: &str) {
        let config = MediaEvent::Config {
            width: 1280,
            height: 720,
            fps: 30,
            codec: "avc1.42E01F".into(),
            annexb: Bytes::from_static(b"sps pps"),
            encoder: EncoderKind::Gpu,
        };
        assert!(self.media.emit(self.hwnd(instance), config));
    }

    async fn logged(&self, line: &str) {
        eventually(line, || self.media.log().iter().any(|l| l == line)).await;
    }
}

async fn answer(r: reqwest::RequestBuilder) -> (StatusCode, Value) {
    let r = r.send().await.unwrap();
    let status = r.status();
    let text = r.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn eventually(what: &str, done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened: {what}");
}

struct Ws(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Ws {
    async fn send(&mut self, bytes: &[u8]) {
        self.0.send(Message::Binary(Bytes::copy_from_slice(bytes))).await.unwrap();
    }

    async fn message(&mut self) -> Message {
        let next = timeout(Duration::from_secs(5), self.0.next()).await;
        next.expect("no message for 5 s").expect("the stream ended").unwrap()
    }

    /// Payload of the next message with one of these types; others are skipped.
    async fn next(&mut self, kinds: &[u8]) -> (u8, Vec<u8>) {
        loop {
            match self.message().await {
                Message::Binary(b) if kinds.contains(&b[0]) => return (b[0], b[13..].to_vec()),
                Message::Binary(_) => {}
                other => panic!("expected {kinds:x?}, got {other:?}"),
            }
        }
    }

    async fn hello(&mut self) -> (Code, bool) {
        let Message::Binary(b) = self.message().await else { panic!("no ServerHello") };
        assert_eq!(b[0], 0x06, "ServerHello comes first");
        (code(&b[15..17]), b[17] == 1)
    }

    async fn status(&mut self, want: Code) {
        let (_, p) = self.next(&[0x07]).await;
        assert_eq!(code(&p), want);
    }

    async fn video(&mut self) -> String {
        let (kind, p) = self.next(&[1, 2, 3]).await;
        if kind == 1 { "config".into() } else { String::from_utf8(p).unwrap() }
    }

    async fn action_result(&mut self) -> (u16, Code) {
        let (_, p) = self.next(&[0x0A]).await;
        (u16::from_be_bytes([p[0], p[1]]), code(&p[2..]))
    }

    /// Within 3 s, so that the login check every 30 s cannot stand in for an immediate close.
    async fn close_code(&mut self) -> u16 {
        let close = async {
            loop {
                match self.message().await {
                    Message::Close(Some(frame)) => return frame.code.into(),
                    Message::Close(None) => panic!("closed without a code"),
                    _ => {}
                }
            }
        };
        timeout(Duration::from_secs(3), close).await.expect("still open after 3 s")
    }
}

fn code(b: &[u8]) -> Code {
    let n = u16::from_be_bytes([b[0], b[1]]);
    let all = [
        Code::Ok,
        Code::Forbidden,
        Code::ProtocolVersion,
        Code::LeaseHeldByOther,
        Code::LeaseRequired,
        Code::LeaseGranted,
        Code::LeaseLost,
        Code::InstanceNotRunning,
        Code::SourceChanged,
        Code::ActionUnsupported,
        Code::QualityChanged,
        Code::NotFound,
        Code::MacroRunning,
        Code::MacroEnded,
    ];
    all.into_iter().find(|c| *c as u16 == n).unwrap_or_else(|| panic!("unexpected code {n}"))
}

const TOUCH: [u8; 14] = [0x10, 0, 0, 1, 0x3E, 0x80, 0, 0, 0x3F, 0, 0, 0, 0xFF, 0xFF];

// ---- REST ----

#[tokio::test]
async fn every_path_of_the_contract_is_routed_and_needs_a_login() {
    let s = server().await;
    let contract: Value =
        serde_json::from_str(include_str!("../../../../protocol/openapi.json")).unwrap();
    let mut count = 0;
    for (path, methods) in contract["paths"].as_object().unwrap() {
        for method in methods.as_object().unwrap().keys() {
            let method: Method = method.to_uppercase().parse().unwrap();
            let url = s.url(&path.replace("{id}", "ld9:3"));
            let (status, body) = answer(s.http.request(method.clone(), url).json(&json!({}))).await;
            let public = path.ends_with("/login") || path.ends_with("/refresh");
            let want = if public { (400, 1) } else { (401, 2) };
            assert_eq!(
                (status.as_u16(), body["code"].as_u64()),
                (want.0, Some(want.1)),
                "{method} {path}"
            );
            count += 1;
        }
    }
    assert!(count > 20, "{count} operations");
    for path in ["/api/v1/nothing", "/api/x"] {
        let (status, body) = answer(s.http.get(s.url(path))).await;
        assert_eq!((status.as_u16(), body["error"].as_str()), (404, Some("NOT_FOUND")), "{path}");
    }
}

#[tokio::test]
async fn web_login_uses_a_strict_cookie_and_needs_origin() {
    let s = server().await;
    s.add_user("an", Role::Viewer, &["ld9:3"], None);
    let body = json!({"username": "an", "password": PASSWORD, "client": "web"});
    let login = || s.http.post(s.url("/api/v1/auth/login")).json(&body);
    assert_eq!(answer(login()).await.0, 403, "without Origin");
    assert_eq!(answer(login().header("origin", "http://evil")).await.0, 403);

    let r = login().header("origin", ORIGIN).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let cookie = r.headers()["set-cookie"].to_str().unwrap().to_owned();
    for part in ["ldr_session=", "HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    let user: Value = r.json().await.unwrap();
    assert_eq!(user["user"]["username"], "an");
    assert!(user.get("access_token").is_none());

    let cookie = cookie.split(';').next().unwrap();
    let me = || s.http.get(s.url("/api/v1/auth/me")).header("cookie", cookie);
    assert_eq!(answer(me()).await.1["instances"], json!(["ld9:3"]));
    let token = cookie.split('=').nth(1).unwrap();
    assert_eq!(answer(s.http.get(s.url("/api/v1/auth/me")).bearer_auth(token)).await.0, 401);

    let logout = || s.http.post(s.url("/api/v1/auth/logout")).header("cookie", cookie);
    assert_eq!(answer(logout()).await.0, 403, "CSRF");
    assert_eq!(answer(logout().header("origin", ORIGIN)).await.0, 204);
    assert_eq!(answer(me()).await.0, 401);
}

#[tokio::test]
async fn a_browser_stays_signed_in_only_when_asked_to() {
    let s = server().await;
    s.add_user("an", Role::Viewer, &["ld9:3"], None);
    for (remember, secs) in [(json!(false), 12 * 3600), (json!(true), 30 * 86400)] {
        let body =
            json!({"username": "an", "password": PASSWORD, "client": "web", "remember": remember});
        let login = s.http.post(s.url("/api/v1/auth/login")).json(&body).header("origin", ORIGIN);
        let r = login.send().await.unwrap();
        let cookie = r.headers()["set-cookie"].to_str().unwrap().to_owned();
        assert!(cookie.contains(&format!("Max-Age={secs};")), "{cookie}");
        // The server itself forgets the session at the same time.
        let token = cookie.split(['=', ';']).nth(1).unwrap().to_owned();
        let known = |at: i64| {
            let hash = auth::token_hash(&token);
            s.app.db.with(|c| db::authenticate(c, &hash, TokenKind::Session, at)).unwrap().is_some()
        };
        assert!(known(db::now() + secs - 60));
        assert!(!known(db::now() + secs + 60));
    }
}

#[tokio::test]
async fn admins_need_a_fresh_totp_code_and_guessing_is_limited() {
    let s = server().await;
    let (secret, _) = auth::new_totp("root").unwrap();
    s.add_user("root", Role::Admin, &[], Some(secret.clone()));
    s.add_user("bare", Role::Admin, &[], None);
    let login = async |user: &str, password: &str, totp: Value| {
        let body =
            json!({"username": user, "password": password, "totp": totp, "client": "android"});
        let (status, body) = answer(s.http.post(s.url("/api/v1/auth/login")).json(&body)).await;
        (status.as_u16(), body["error"].as_str().unwrap_or("").to_owned())
    };
    let code = {
        use totp_rs::{Builder, Secret};
        let secret = Secret::try_from_base32(&secret).unwrap();
        let totp = Builder::new().with_secret(secret).with_account_name("root").build().unwrap();
        totp.generate_current().to_string()
    };
    assert_eq!(login("root", PASSWORD, Value::Null).await, (401, "TOTP_REQUIRED".into()));
    assert_eq!(login("root", "wrong", Value::Null).await, (401, "UNAUTHORIZED".into()));
    assert_eq!(login("root", PASSWORD, json!("000")).await, (401, "UNAUTHORIZED".into()));
    assert_eq!(login("root", PASSWORD, json!(code)).await.0, 200);
    assert_eq!(login("root", PASSWORD, json!(code)).await.0, 401, "a code works once");
    assert_eq!(login("bare", PASSWORD, Value::Null).await.0, 401, "no admin without TOTP");

    for _ in 0..4 {
        assert_eq!(login("root", "wrong", Value::Null).await.0, 401);
    }
    assert_eq!(login("root", PASSWORD, Value::Null).await, (429, "RATE_LIMITED".into()));
}

#[tokio::test]
async fn reusing_a_refresh_token_ends_the_login_and_its_sockets() {
    let s = server().await;
    s.add_user("an", Role::Viewer, &["ld9:3"], None);
    let body = json!({"username": "an", "password": PASSWORD, "client": "android"});
    let (_, first) = answer(s.http.post(s.url("/api/v1/auth/login")).json(&body)).await;
    let refresh = async |token: &Value| {
        let body = json!({ "refresh_token": token });
        answer(s.http.post(s.url("/api/v1/auth/refresh")).json(&body)).await
    };
    let (status, second) = refresh(&first["refresh_token"]).await;
    assert_eq!(status, 200);
    let who = Login { id: 0, token: second["access_token"].as_str().unwrap().into() };
    let mut ws = s.view(&who, "ld9:3").await;
    let (status, third) = refresh(&second["refresh_token"]).await;
    assert_eq!(status, 200);

    assert_eq!(refresh(&first["refresh_token"]).await.0, 401);
    assert_eq!(ws.close_code().await, 1008);
    assert_eq!(s.get(&who, "/api/v1/auth/me").await.0, 401);
    assert_eq!(refresh(&third["refresh_token"]).await.0, 401);
}

#[tokio::test]
async fn a_new_password_ends_the_other_logins() {
    let s = server().await;
    let id = s.add_user("an", Role::Viewer, &["ld9:3"], None);
    let login = || {
        let token = auth::new_token();
        let row = auth::token_row(&token, TokenKind::Access, db::now());
        s.app.db.with(|c| db::start_login(c, id, &[row])).unwrap().unwrap();
        Login { id, token }
    };
    let (here, stolen) = (login(), login());
    let mut ws = s.view(&stolen, "ld9:3").await;
    let change = async |current: &str, new: &str| {
        let body = json!({ "current": current, "new": new });
        s.post(&here, "/api/v1/auth/password", body).await.0.as_u16()
    };
    assert_eq!(change(PASSWORD, "too short").await, 400);
    assert_eq!(change("wrong password", "another long one").await, 403);
    assert_eq!(s.get(&stolen, "/api/v1/auth/me").await.0, 200, "nothing has changed yet");
    assert_eq!(change(PASSWORD, "another long one").await, 204);

    assert_eq!(ws.close_code().await, 1008);
    assert_eq!(s.get(&stolen, "/api/v1/auth/me").await.0, 401);
    assert_eq!(s.get(&here, "/api/v1/auth/me").await.0, 200, "this device stays signed in");
    let sign_in = async |password: &str| {
        let body = json!({"username": "an", "password": password, "client": "android"});
        answer(s.http.post(s.url("/api/v1/auth/login")).json(&body)).await.0.as_u16()
    };
    assert_eq!((sign_in(PASSWORD).await, sign_in("another long one").await), (401, 200));
}

#[tokio::test]
async fn users_reach_only_their_own_instances() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:3"]);
    let (_, list) = s.get(&an, "/api/v1/instances").await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!((&list[0]["id"], &list[0]["state"]), (&json!("ld9:3"), &json!("running")));

    // Another instance, one that does not exist, and spellings that are not ids.
    for (id, want) in [("ld9:4", 403), ("ld9:99", 403), ("ld9:03", 404), ("..%2Fx", 404)] {
        for (method, action, body) in [
            (Method::POST, "launch", Value::Null),
            (Method::POST, "quit", Value::Null),
            (Method::POST, "reboot", Value::Null),
            (Method::GET, "thumbnail", Value::Null),
            (Method::GET, "macros", Value::Null),
            (Method::POST, "macros/run", json!({"name": "short"})),
            (Method::POST, "macros/stop", Value::Null),
            (Method::POST, "apps/run", json!({"package": "com.x"})),
            (Method::POST, "apps/kill", json!({"package": "com.x"})),
        ] {
            let path = format!("/api/v1/instances/{id}/{action}");
            assert_eq!(s.call(&an, method, &path, body).await.0, want, "{path}");
        }
    }
    let ticket = s.post(&an, "/api/v1/ws-ticket", json!({"instance_id": "ld9:4"})).await;
    assert_eq!(ticket.0, 403);
    assert!(s.console.calls.lock().unwrap().is_empty(), "nothing reached ldconsole");

    // A stream of somebody else counts, but is not listed.
    let admin = s.login("root", Role::Admin, &[]);
    let _ws = s.view(&admin, "ld9:4").await;
    let (_, sessions) = s.get(&an, "/api/v1/sessions").await;
    assert_eq!(sessions, json!({"slots": []}));
    assert_eq!(s.get(&admin, "/api/v1/sessions").await.1["slots"][0]["instance_id"], "ld9:4");
}

#[tokio::test]
async fn admin_endpoints_refuse_everybody_else() {
    let s = server().await;
    let new_user =
        json!({"username": "x", "password": "0123456789", "role": "viewer", "instances": []});
    for role in [Role::Operator, Role::Viewer] {
        let who = s.login(&format!("{role:?}"), role, &["ld9:3"]);
        for (method, path, body) in [
            (Method::GET, "/api/v1/users".to_owned(), Value::Null),
            (Method::POST, "/api/v1/users".to_owned(), new_user.clone()),
            (Method::DELETE, "/api/v1/users/1".to_owned(), Value::Null),
            (Method::PUT, format!("/api/v1/users/{}/instances", who.id), json!({"instances": []})),
            (Method::GET, "/api/v1/audit".to_owned(), Value::Null),
            (Method::GET, "/api/v1/settings".to_owned(), Value::Null),
            (Method::PUT, "/api/v1/settings".to_owned(), json!({"encoder": "gpu"})),
            (Method::DELETE, "/api/v1/sessions/leases/ld9:3".to_owned(), Value::Null),
        ] {
            assert_eq!(s.call(&who, method.clone(), &path, body).await.0, 403, "{method} {path}");
        }
    }
    let viewer = s.login("v", Role::Viewer, &["ld9:3"]);
    assert_eq!(s.post(&viewer, "/api/v1/instances/ld9:3/quit", Value::Null).await.0, 403);
}

#[tokio::test]
async fn admin_manages_users_and_sees_the_audit_log() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let create = async |name: &str, password: &str, role: &str, instance: &str| {
        let body =
            json!({"username": name, "password": password, "role": role, "instances": [instance]});
        s.post(&root, "/api/v1/users", body).await
    };
    let (status, user) = create("an", "0123456789", "operator", "ld9:3").await;
    assert_eq!((status.as_u16(), &user["role"]), (201, &json!("operator")));
    assert!(user.get("password_hash").is_none());
    assert_eq!(create("AN", "0123456789", "viewer", "ld9:3").await.0, 400, "taken");
    assert_eq!(create("b", "short", "viewer", "ld9:3").await.0, 400);
    assert_eq!(create("b", "0123456789", "admin", "ld9:3").await.0, 400);
    assert_eq!(create("b", "0123456789", "viewer", "ld9:03").await.0, 400);
    assert_eq!(create("a b", "0123456789", "viewer", "ld9:3").await.0, 400);

    let path = format!("/api/v1/users/{}", root.id);
    assert_eq!(s.call(&root, Method::DELETE, &path, Value::Null).await.0, 400, "not oneself");
    assert_eq!(s.get(&root, "/api/v1/users").await.1.as_array().unwrap().len(), 2);
    assert_eq!(s.get(&root, "/api/v1/audit?limit=501").await.0, 400);
    for _ in 0..50 {
        let (_, log) = s.get(&root, "/api/v1/audit?limit=5").await;
        if log[0]["action"] == "user.create" {
            assert_eq!((&log[0]["username"], &log[0]["target"]), (&json!("root"), &json!("an")));
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no audit entry");
}

#[tokio::test]
async fn instance_commands_and_thumbnail() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:0", "ld9:3"]);
    let thumbnail = s.url("/api/v1/instances/ld9:3/thumbnail");
    let r = s.http.get(thumbnail).bearer_auth(&an.token).send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "image/jpeg");
    assert!(r.bytes().await.unwrap().starts_with(&[0xFF, 0xD8]));
    let (status, body) = s.get(&an, "/api/v1/instances/ld9:0/thumbnail").await;
    assert_eq!((status.as_u16(), body["error"].as_str()), (404, Some("INSTANCE_NOT_RUNNING")));

    assert_eq!(s.post(&an, "/api/v1/instances/ld9:0/launch", Value::Null).await.0, 202);
    let id = "ld9:0".parse().unwrap();
    eventually("launch", || s.app.ld.target(id).is_some()).await;
    assert_eq!(s.post(&an, "/api/v1/instances/ld9:0/quit", Value::Null).await.0, 202);
    assert_eq!(*s.console.calls.lock().unwrap(), ["launch --index 0", "quit --index 0"]);

    let run = "/api/v1/instances/ld9:3/apps/run";
    let (status, body) = s.post(&an, run, json!({"package": "com.x"})).await;
    assert_eq!((status.as_u16(), body["error"].as_str()), (409, Some("LEASE_REQUIRED")));
    let _ws = s.control(&an, "ld9:3").await;
    assert_eq!(s.post(&an, run, json!({"package": "com.x --index 4"})).await.0, 400);
    assert_eq!(s.post(&an, run, json!({"package": "com.x"})).await.0, 202);
    assert_eq!(s.console.calls.lock().unwrap()[2], "runapp --index 3 --packagename com.x");

    let (_, macros) = s.get(&an, "/api/v1/instances/ld9:3/macros").await;
    assert_eq!(macros[1], json!({"name": "short", "duration_ms": 1500}));
    let run = "/api/v1/instances/ld9:3/macros/run";
    assert_eq!(s.post(&an, run, json!({"name": "../short"})).await.0, 404);
    assert_eq!(s.post(&an, run, json!({"name": "short"})).await.0, 501, "needs ADB");
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(s.post(&an, run, json!({"name": "broken"})).await.0, 501);
    assert_eq!(s.post(&an, run, json!({"name": "short"})).await.0, 202);
    assert_eq!(s.post(&an, run, json!({"name": "short"})).await.0, 409);
    let id = "ld9:3".parse().unwrap();
    eventually("macro end", || !s.app.macros.is_running(id)).await;

    eventually("metrics", || {
        serde_json::to_value(&*s.app.metrics.lock().unwrap()).unwrap()["vram_total_mb"] == 12288
    })
    .await;
    let (_, metrics) = s.get(&an, "/api/v1/system/metrics").await;
    assert!(metrics["ram_total_mb"].as_u64().unwrap() > 1000);
}

#[tokio::test]
async fn static_files_and_security_headers() {
    let web = std::env::temp_dir().join(format!("ldr-web-{}", std::process::id()));
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<app>").unwrap();
    std::fs::write(web.join("main.js"), "js").unwrap();
    std::fs::write(web.with_extension("secret"), "secret").unwrap();
    let s = server_with(|c| c.web_dir = web.clone()).await;
    let get = async |path: &str| {
        let r = s.http.get(s.url(path)).send().await.unwrap();
        (r.status().as_u16(), r.headers().clone(), r.text().await.unwrap())
    };
    let (status, headers, body) = get("/").await;
    assert_eq!((status, body.as_str()), (200, "<app>"));
    let csp = headers["content-security-policy"].to_str().unwrap();
    assert!(
        csp.starts_with("default-src 'none'; script-src 'self';")
            && csp.contains("frame-ancestors 'none'")
    );
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(get("/main.js").await.2, "js");
    let (status, _, body) = get("/viewer/ld9:3").await;
    assert_eq!((status, body.as_str()), (200, "<app>"), "SPA route");
    let name = web.with_extension("secret").file_name().unwrap().to_str().unwrap().to_owned();
    for path in [format!("/..%2F{name}"), format!("/..%5C{name}")] {
        assert!(!get(&path).await.2.contains("secret"), "{path}");
    }
    assert_eq!(get("/api/v1/auth/me").await.1["cache-control"], "no-store");
    std::fs::remove_dir_all(&web).unwrap();
    std::fs::remove_file(web.with_extension("secret")).unwrap();
}

// ---- WebSocket ----

#[tokio::test]
async fn tickets_are_bound_to_one_instance_and_work_once() {
    let s = server().await;
    let an = s.login("an", Role::Viewer, &["ld9:3", "ld9:4"]);
    let t = s.ticket(&an, "ld9:3").await;
    assert_eq!(s.socket("ld9:3", &t, Some("http://evil")).await.err(), Some(StatusCode::FORBIDDEN));
    assert!(s.socket("ld9:3", &t, Some(ORIGIN)).await.is_ok());
    assert_eq!(s.socket("ld9:3", &t, None).await.err(), Some(StatusCode::UNAUTHORIZED), "reuse");
    let t = s.ticket(&an, "ld9:3").await;
    assert_eq!(s.socket("ld9:4", &t, None).await.err(), Some(StatusCode::UNAUTHORIZED));
    assert_eq!(s.socket("ld9:3", "guess", None).await.err(), Some(StatusCode::UNAUTHORIZED));
}

#[tokio::test]
async fn a_browser_ticket_needs_origin() {
    let s = server().await;
    let id = s.add_user("an", Role::Viewer, &["ld9:3"], None);
    let session = auth::new_token();
    let row = auth::token_row(&session, TokenKind::Session, db::now());
    s.app.db.with(|c| db::start_login(c, id, &[row])).unwrap().unwrap();
    let request = s
        .http
        .post(s.url("/api/v1/ws-ticket"))
        .header("cookie", format!("ldr_session={session}"))
        .header("origin", ORIGIN)
        .json(&json!({"instance_id": "ld9:3"}));
    let ticket = answer(request).await.1["ticket"].as_str().unwrap().to_owned();
    assert_eq!(s.socket("ld9:3", &ticket, None).await.err(), Some(StatusCode::FORBIDDEN));
}

#[tokio::test]
async fn a_late_viewer_gets_config_and_waits_for_an_idr() {
    let s = server().await;
    let an = s.login("an", Role::Viewer, &["ld9:3"]);
    let mut first = s.view(&an, "ld9:3").await;
    s.config("ld9:3");
    s.frame("ld9:3", true, "i1");
    s.frame("ld9:3", false, "p1");
    for want in ["config", "i1", "p1"] {
        assert_eq!(first.video().await, want);
    }
    let mut late = s.view(&an, "ld9:3").await;
    assert_eq!(late.video().await, "config");
    s.logged(&format!("{} keyframe", s.hwnd("ld9:3"))).await;
    s.frame("ld9:3", false, "p2");
    s.frame("ld9:3", true, "i2");
    assert_eq!(late.video().await, "i2", "p2 refers to a frame it never had");
    assert_eq!(first.video().await, "p2");
    assert_eq!(first.video().await, "i2");
    assert_eq!(s.media.sessions(), 1, "both share one session");

    let (_, stats) = first.next(&[0x05]).await;
    assert_eq!(stats[10..], [2, 2], "GPU, two viewers");
    first.send(&[0x17, 1, 2, 3, 4, 5, 6, 7, 8]).await;
    assert_eq!(first.next(&[0x08]).await.1, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[tokio::test]
async fn protocol_errors_close_with_1002() {
    let s = server().await;
    let an = s.login("an", Role::Viewer, &["ld9:3"]);
    let t = s.ticket(&an, "ld9:3").await;
    let mut ws = s.socket("ld9:3", &t, None).await.unwrap();
    ws.send(&[0x16]).await;
    assert_eq!(ws.close_code().await, 1002, "Hello must come first");

    let mut ws = s.view(&an, "ld9:3").await;
    ws.send(&[0x7F]).await;
    assert_eq!(ws.close_code().await, 1002);

    let mut ws = s.view(&an, "ld9:3").await;
    ws.send(&[0x13; 5000]).await;
    assert_eq!(ws.close_code().await, 1002, "larger than any message");

    let mut ws = s.view(&an, "ld9:3").await;
    ws.0.send(Message::Text("hi".into())).await.unwrap();
    assert_eq!(ws.close_code().await, 1002);

    let t = s.ticket(&an, "ld9:3").await;
    let mut ws = s.socket("ld9:3", &t, None).await.unwrap();
    ws.send(&[0x15, 0, 2]).await;
    assert_eq!(ws.hello().await.0, Code::ProtocolVersion);
    assert_eq!(ws.close_code().await, 1008);

    let t = s.ticket(&an, "ld9:3").await;
    let mut silent = s.socket("ld9:3", &t, None).await.unwrap();
    let next = timeout(Duration::from_secs(8), silent.0.next()).await;
    let Ok(Some(Ok(Message::Close(Some(frame))))) = next else { panic!("{next:?}") };
    assert_eq!(u16::from(frame.code), 1002, "no Hello within 5 s");
}

#[tokio::test]
async fn every_instance_can_be_controlled_at_once_and_viewers_share_a_stream() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let mut open = Vec::new();
    for n in 2..12 {
        open.push(s.control(&root, &format!("ld9:{n}")).await);
    }
    open.push(s.view(&root, "ld9:2").await);
    assert_eq!(s.media.sessions(), 10);
    let (_, sessions) = s.get(&root, "/api/v1/sessions").await;
    let slots = sessions["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 10);
    assert!(slots.iter().all(|slot| slot["lease_user"] == "root"));
}

#[tokio::test]
async fn a_stream_stops_five_seconds_after_its_last_viewer() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    drop(s.view(&root, "ld9:3").await);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(s.media.sessions(), 1);
    drop(s.view(&root, "ld9:3").await);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(s.media.sessions(), 1, "coming back starts the time again");
    eventually("stop", || s.media.sessions() == 0).await;
}

#[tokio::test]
async fn an_instance_that_is_not_running_cannot_be_viewed() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let mut ws = s.open(&root, "ld9:0", false).await;
    assert_eq!(ws.hello().await.0, Code::InstanceNotRunning);
    assert_eq!(ws.close_code().await, 1008);
}

#[tokio::test]
async fn one_person_controls_an_instance() {
    let s = server().await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let instances = ["ld9:2"];
    let an = s.login("an", Role::Operator, &instances);
    let binh = s.login("binh", Role::Operator, &instances);
    let viewer = s.login("v", Role::Viewer, &instances);

    let mut a = s.control(&an, "ld9:2").await;
    let mut b = s.open(&binh, "ld9:2", true).await;
    assert_eq!(b.hello().await, (Code::Ok, false), "may still watch");
    b.status(Code::LeaseHeldByOther).await;
    let mut v = s.open(&viewer, "ld9:2", true).await;
    assert_eq!(v.hello().await, (Code::Ok, false));
    v.status(Code::Forbidden).await;

    // While somebody else is using it, everything is refused.
    b.send(&TOUCH).await;
    b.status(Code::LeaseHeldByOther).await;
    v.send(&TOUCH).await;
    v.status(Code::Forbidden).await;
    b.send(&[0x19, 0, 7, 0, 1]).await;
    assert_eq!(b.action_result().await, (7, Code::LeaseHeldByOther));
    b.send(&[0x1A, 1, 0, 8, 0, 1, b'x']).await;
    assert_eq!(b.action_result().await, (8, Code::LeaseHeldByOther));
    b.send(&[0x14, 2, 0]).await;
    b.status(Code::LeaseHeldByOther).await;
    assert_eq!(s.post(&binh, "/api/v1/instances/ld9:2/quit", Value::Null).await.0, 409);

    let hwnd = s.hwnd("ld9:2");
    a.send(&TOUCH).await;
    let touches = s.console.touches.clone();
    let count = |value: fn(&[u8]) -> bool| {
        let sent = touches.lock().unwrap();
        sent.chunks(24).filter(|e| e[16] == 3 && e[18] == 0x39 && value(&e[20..24])).count()
    };
    eventually("the finger", || count(|v| v != [0xFF; 4]) == 1).await;
    a.send(&[0x19, 0, 9, 0, 1]).await;
    assert_eq!(a.action_result().await, (9, Code::Ok));
    assert_eq!(
        *s.console.calls.lock().unwrap(),
        ["action --index 2 --key call.keyboard --value back"]
    );
    a.send(&[0x1A, 1, 0, 8, 0, 1, b'x']).await;
    assert_eq!(a.action_result().await, (8, Code::NotFound));
    a.send(&[0x14, 2, 0]).await;
    let (_, p) = b.next(&[0x07]).await;
    assert_eq!(
        (code(&p), &p[2..]),
        (Code::QualityChanged, &[0, 0, 2, 0][..]),
        "preset << 8 | encoder"
    );
    a.status(Code::QualityChanged).await;
    s.logged(&format!("{hwnd} quality Smooth Cpu")).await;
    for (preset, name) in [(3, "FullHd"), (4, "FullHdSmooth")] {
        a.send(&[0x14, preset, 0]).await;
        let (_, p) = b.next(&[0x07]).await;
        assert_eq!(&p[2..], [0, 0, preset, 0]);
        a.status(Code::QualityChanged).await;
        s.logged(&format!("{hwnd} quality {name} Cpu")).await;
    }

    // Giving it back lets the next one in, and lets go of everything that was held.
    a.send(&[0x18, 1]).await;
    a.status(Code::LeaseLost).await;
    s.logged(&format!("{hwnd} release_all")).await;
    eventually("the finger up again", || count(|v| v == [0xFF; 4]) == 1).await;
    b.send(&[0x18, 0]).await;
    b.status(Code::LeaseGranted).await;
}

#[tokio::test]
async fn a_macro_plays_alone_and_outlives_the_page() {
    let s = server().await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let mut a = s.control(&an, "ld9:2").await;
    let id = "ld9:2".parse().unwrap();
    let name = "Thợ xây";
    let mut run = vec![0x1A, 1, 0, 1, 0, name.len() as u8];
    run.extend_from_slice(name.as_bytes());
    let end = |p: &[u8]| (code(p), p[5]);

    a.send(&run).await;
    a.status(Code::MacroRunning).await;
    assert_eq!(a.action_result().await, (1, Code::Ok));
    run[3] = 2;
    a.send(&run).await;
    assert_eq!(a.action_result().await, (2, Code::MacroRunning), "one at a time");
    a.send(&TOUCH).await;
    let touches = s.console.touches.clone();
    eventually("touches", || !touches.lock().unwrap().is_empty()).await;
    a.send(&[0x1A, 0, 0, 3, 0, 0]).await;
    // The two answers come from different places, in either order.
    let mut answers = [a.next(&[0x07, 0x0A]).await, a.next(&[0x07, 0x0A]).await];
    answers.sort();
    assert_eq!(end(&answers[0].1), (Code::MacroEnded, 1), "stopped");
    assert_eq!(answers[1], (0x0A, vec![0, 3, 0, 0]));
    assert!(
        !s.media.log().iter().any(|l| l.contains("touch")),
        "it goes through the macro, not the window"
    );

    // Closing the page leaves it playing, and it keeps other people out.
    a.send(&run).await;
    a.status(Code::MacroRunning).await;
    drop(a);
    eventually("the page is gone", || s.app.leases.used() == 0).await;
    let binh = s.login("binh", Role::Operator, &["ld9:2"]);
    let (_, list) = s.get(&binh, "/api/v1/instances").await;
    assert_eq!(list[0]["macro_name"], name);
    let mut b = s.open(&binh, "ld9:2", true).await;
    assert_eq!(b.hello().await, (Code::Ok, false));
    b.status(Code::LeaseHeldByOther).await;
    b.status(Code::MacroRunning).await;

    // Losing the permission stops it, and the last thing sent lets go of the screen.
    s.app.enforce_instances(an.id, &[]);
    b.status(Code::MacroEnded).await;
    eventually("macro end", || !s.app.macros.is_running(id)).await;
    let sent = touches.lock().unwrap().clone();
    let count = |value: i32| {
        let tracking = |e: &&[u8]| e[18..20] == [0x39, 0] && (e[20..24] == value.to_le_bytes());
        sent.chunks(24).filter(tracking).count()
    };
    let downs = sent.chunks(24).filter(|e| e[18..20] == [0x39, 0]).count() - count(-1);
    assert_eq!(downs, count(-1), "every finger that went down came up");
}

#[tokio::test]
async fn acting_takes_control_without_asking() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let mut a = s.view(&an, "ld9:2").await;
    a.send(&TOUCH).await;
    a.status(Code::LeaseGranted).await;
    a.send(&[0x18, 1]).await;
    a.status(Code::LeaseLost).await;
    a.send(&[0x19, 0, 7, 0, 1]).await;
    a.status(Code::LeaseGranted).await;
    assert_eq!(a.action_result().await, (7, Code::Ok));
}

#[tokio::test]
async fn one_user_plays_macros_on_several_instances_without_opening_them() {
    let s = server().await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let ids = ["ld9:2", "ld9:3", "ld9:4", "ld9:5", "ld9:6", "ld9:7", "ld9:8"];
    let an = s.login("an", Role::Operator, &ids);
    let binh = s.login("binh", Role::Operator, &ids);
    let viewer = s.login("v", Role::Viewer, &ids);
    let path = |id: &str, verb: &str| format!("/api/v1/instances/{id}/macros/{verb}");
    let body = json!({"name": "Thợ xây"});
    assert_eq!(s.post(&viewer, &path("ld9:2", "run"), body.clone()).await.0, 403);
    let starts = ids.map(|id| {
        let (s, an, body, path) = (&s, &an, body.clone(), path(id, "run"));
        async move { s.post(an, &path, body).await.0 }
    });
    assert!(futures_util::future::join_all(starts).await.iter().all(|status| *status == 202));
    let playing = || ids.iter().filter(|id| s.app.macros.is_running(id.parse().unwrap())).count();
    assert_eq!(playing(), 7);
    assert_eq!(s.post(&binh, &path("ld9:2", "run"), body).await.0, 409, "in use");

    // Anybody who may operate the instance can stop it.
    assert_eq!(s.post(&viewer, &path("ld9:2", "stop"), Value::Null).await.0, 403);
    assert_eq!(s.post(&binh, &path("ld9:2", "stop"), Value::Null).await.0, 202);
    eventually("one has stopped", || playing() == 6).await;
    s.app.macros.stop(|_, user| user == an.id);
    eventually("all have stopped", || playing() == 0).await;
}

#[tokio::test]
async fn two_live_fingers_reach_the_touch_device() {
    let s = server().await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let mut a = s.control(&an, "ld9:2").await;
    let touches = s.console.touches.clone();
    let mut second = TOUCH;
    second[3] = 2;
    a.send(&TOUCH).await;
    a.send(&second).await;
    let ids = || {
        let sent = touches.lock().unwrap();
        let ids = sent.chunks(24).filter(|e| e[16] == 3 && e[18] == 0x39);
        ids.map(|e| e[20..24] != [0xFF; 4]).collect::<Vec<_>>()
    };
    eventually("both fingers down", || ids() == [true, true]).await;
    // Giving the lease back lifts them.
    a.send(&[0x18, 1]).await;
    eventually("both fingers up again", || ids() == [true, true, false, false]).await;
    assert!(!s.media.log().iter().any(|l| l.contains("touch")));
}

#[tokio::test]
async fn without_adb_a_touch_is_answered_and_the_keyboard_still_works() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let mut a = s.control(&an, "ld9:2").await;
    let id = "ld9:2".parse().unwrap();
    let can_touch = || s.app.leases.holder(id).is_some_and(|l| l.input.can_touch());
    eventually("the answer of ADB", || !can_touch()).await;
    a.send(&TOUCH).await;
    a.status(Code::ActionUnsupported).await;
    // An old page may still send a wheel; it is no error and does nothing.
    a.send(&[0x11, 0, 0x3F, 0, 0, 0, 0x3F, 0, 0, 0, 0, 0, 0, 120]).await;
    a.send(&[0x12, 0, 0, 0x1E]).await;
    s.logged(&format!("{} key true 30", s.hwnd("ld9:2"))).await;
    let log = s.media.log();
    assert!(!log.iter().any(|l| l.contains("touch") || l.contains("scroll")), "{log:?}");
}

#[tokio::test]
async fn an_idle_lease_expires_and_a_disconnect_releases_it() {
    let s = server_with(|c| c.lease_idle_secs = 1).await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let an = s.login("an", Role::Operator, &["ld9:3"]);
    let mut ws = s.control(&an, "ld9:3").await;
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        ws.send(&TOUCH).await;
    }
    assert_eq!(s.app.leases.used(), 1, "activity keeps it");
    ws.status(Code::LeaseLost).await;
    assert_eq!(s.app.leases.used(), 0);
    s.logged(&format!("{} release_all", s.hwnd("ld9:3"))).await;

    ws.send(&[0x18, 0]).await;
    ws.status(Code::LeaseGranted).await;
    drop(ws);
    eventually("release", || s.app.leases.used() == 0).await;
}

#[tokio::test]
async fn admin_revokes_and_a_user_can_move_their_lease() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:3"]);
    let root = s.login("root", Role::Admin, &[]);
    let mut old = s.control(&an, "ld9:3").await;
    let mut new = s.control(&an, "ld9:3").await;
    old.status(Code::LeaseLost).await;
    let (_, list) = s.get(&an, "/api/v1/instances").await;
    assert_eq!(list[0]["lease_user"], "an");

    let path = "/api/v1/sessions/leases/ld9:3";
    assert_eq!(s.call(&root, Method::DELETE, path, Value::Null).await.0, 204);
    new.status(Code::LeaseLost).await;
    assert_eq!(s.call(&root, Method::DELETE, path, Value::Null).await.0, 404);
}

#[tokio::test]
async fn losing_the_permission_or_the_account_ends_sockets_and_leases() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let an = s.login("an", Role::Operator, &["ld9:3", "ld9:4"]);
    let mut kept = s.view(&an, "ld9:4").await;
    let mut lost = s.control(&an, "ld9:3").await;
    let ticket = s.ticket(&an, "ld9:3").await;

    let path = format!("/api/v1/users/{}/instances", an.id);
    let body = json!({"instances": ["ld9:4"]});
    assert_eq!(s.call(&root, Method::PUT, &path, body).await.0, 204);
    assert_eq!(s.app.leases.used(), 0, "at once, not when the socket has closed");
    assert_eq!(lost.close_code().await, 1008);
    kept.send(&[0x17, 0, 0, 0, 0, 0, 0, 0, 1]).await;
    kept.next(&[0x08]).await;

    // A ticket from before the change no longer helps.
    let mut ws = s.socket("ld9:3", &ticket, None).await.unwrap();
    ws.send(&[0x15, 0, 1, 0, 1, 0, 5, 0, 2, 0xD0]).await;
    assert_eq!(ws.hello().await.0, Code::Forbidden);

    let path = format!("/api/v1/users/{}", an.id);
    assert_eq!(s.call(&root, Method::DELETE, &path, Value::Null).await.0, 204);
    assert_eq!(kept.close_code().await, 1008);
    assert_eq!(s.get(&an, "/api/v1/auth/me").await.0, 401);
}

#[tokio::test]
async fn the_encoder_setting_is_cpu_at_first_and_moves_running_streams() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let path = "/api/v1/settings";
    assert_eq!(s.get(&root, path).await.1, json!({"encoder": "cpu", "android": []}));
    let _follows = s.view(&root, "ld9:3").await;
    let mut chose_cpu = s.view(&root, "ld9:4").await;
    chose_cpu.send(&[0x14, 1, 1]).await;
    chose_cpu.status(Code::QualityChanged).await;

    let put = async |encoder: &str| {
        s.call(&root, Method::PUT, path, json!({"encoder": encoder})).await.0.as_u16()
    };
    assert_eq!((put("tpu").await, put("gpu").await), (400, 204));
    s.logged(&format!("{} quality Standard Gpu", s.hwnd("ld9:3"))).await;
    let other = format!("{} quality Standard Gpu", s.hwnd("ld9:4"));
    assert!(!s.media.log().contains(&other), "an own choice stays");
    let stored = s.app.db.with(|c| db::setting(c, "encoder")).unwrap();
    assert_eq!(stored.as_deref(), Some("gpu"));
}

#[tokio::test]
async fn chosen_instances_show_the_picture_of_android_and_fall_back_to_the_window() {
    let s = server().await;
    let root = s.login("root", Role::Admin, &[]);
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let path = "/api/v1/settings";
    let put = async |body: Value| s.call(&root, Method::PUT, path, body).await.0.as_u16();
    let screens = || s.console.screens.lock().unwrap().clone();
    let hwnd = s.hwnd("ld9:2");
    let window_starts =
        || s.media.log().iter().filter(|l| l.starts_with(&format!("{hwnd} start"))).count();

    let mut a = s.view(&an, "ld9:2").await;
    s.logged(&format!("{hwnd} start Standard Cpu")).await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(put(json!({"encoder": "cpu", "android": ["ld9:x"]})).await, 400);
    assert_eq!(put(json!({"encoder": "cpu", "android": ["ld9:2"]})).await, 204);
    // Whoever is watching is moved, and the window is let go.
    a.status(Code::SourceChanged).await;
    let (_, config) = a.next(&[0x01]).await;
    assert_eq!(config[..4], [0x06, 0x40, 0x03, 0x84], "1600x900");
    s.logged(&format!("{hwnd} stop")).await;
    assert_eq!(screens(), ["2 start Standard"]);
    a.send(&[0x14, 0, 0]).await;
    eventually("the preset", || screens().last().is_some_and(|l| l == "2 quality Saver")).await;
    let (_, sessions) = s.get(&root, "/api/v1/sessions").await;
    assert_eq!(sessions["slots"][0]["encoder"], "android");

    // An old page that knows only the encoder leaves the list alone.
    assert_eq!(put(json!({"encoder": "gpu"})).await, 204);
    assert_eq!(s.get(&root, path).await.1, json!({"encoder": "gpu", "android": ["ld9:2"]}));
    let stored = s.app.db.with(|c| db::setting(c, "android")).unwrap();
    assert_eq!(stored.as_deref(), Some("ld9:2"));

    // Without ADB the window is captured as before.
    assert_eq!((window_starts(), put(json!({"encoder": "gpu", "android": []})).await), (1, 204));
    eventually("the window again", || window_starts() == 2).await;
    s.console.adb.store(false, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(put(json!({"encoder": "gpu", "android": ["ld9:2", "ld9:3"]})).await, 204);
    let _never_worked = s.view(&root, "ld9:3").await;
    s.logged(&format!("{} start Standard Gpu", s.hwnd("ld9:3"))).await;
    // It has worked here, so it is waited for: capturing the window disturbs whoever uses the PC.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(window_starts(), 2);
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    // Tried again after a pause that grows, and only every other second.
    for _ in 0..3 {
        if screens().iter().filter(|l| l.contains("start")).count() < 2 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    let starts: Vec<_> = screens().into_iter().filter(|l| l.contains("start")).collect();
    assert_eq!(starts, ["2 start Standard", "2 start Saver"]);
}

#[tokio::test]
async fn windows_are_never_captured_unless_the_config_says_so() {
    let s = server_with(|c| c.window_capture = false).await;
    let an = s.login("an", Role::Operator, &["ld9:2", "ld14:0"]);
    let starts = || s.media.log().iter().filter(|l| l.contains("start")).count();
    for id in ["ld9:2", "ld14:0"] {
        let mut a = s.open(&an, id, true).await;
        assert_eq!(a.hello().await, (Code::ActionUnsupported, false), "{id} has no ADB");
    }
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut open = Vec::new();
    for id in ["ld9:2", "ld14:0"] {
        open.push(s.control(&an, id).await);
    }
    assert_eq!(*s.console.screens.lock().unwrap(), ["2 start Standard", "0 start Standard"]);
    assert_eq!(starts(), 0);
}

#[tokio::test]
async fn groups_follow_ldmultiplayer_or_the_users_own_choice() {
    let folder = std::env::temp_dir().join(format!("ldr-groups-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("ldmutiplayer/data")).unwrap();
    let file = folder.join("ldmutiplayer/data/groupsV2");
    std::fs::write(&file, "leidian9\r\nFarm|83886082|83886083||left=0\r\nBoss|83886084||x\r\n")
        .unwrap();
    let s = server_with(|c| c.ld14_path = Some(folder.join("LDPlayer14"))).await;
    let root = s.login("root", Role::Admin, &[]);
    let an = s.login("an", Role::Viewer, &["ld9:3"]);
    let path = "/api/v1/groups";
    let farm = |ids: &[&str]| json!({"name": "Farm", "instances": ids});
    let (_, all) = s.get(&root, path).await;
    let boss = json!({"name": "Boss", "instances": ["ld9:4"]});
    assert_eq!(all["ldmulti"], json!([farm(&["ld9:2", "ld9:3"]), boss]));
    let (_, seen) = s.get(&an, path).await;
    let want = json!({"source": "ldmulti", "ldmulti": [farm(&["ld9:3"])], "own": []});
    assert_eq!(seen, want, "nothing about other instances");

    let own = json!({"source": "own", "own": [{"name": "Của tôi", "instances": ["ld9:3"]}]});
    assert_eq!(s.call(&an, Method::PUT, path, own.clone()).await.0, 204);
    let (_, seen) = s.get(&an, path).await;
    assert_eq!((&seen["source"], &seen["own"]), (&own["source"], &own["own"]));
    assert_eq!(s.get(&root, path).await.1["source"], "ldmulti", "only for this user");
    let twice = json!({"source": "own", "own": [farm(&["ld9:3", "ld9:3"])]});
    assert_eq!(s.call(&an, Method::PUT, path, twice).await.0, 400);

    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(s.get(&root, path).await.1["ldmulti"], Value::Null);
}

#[tokio::test]
async fn viewers_stay_connected_while_an_instance_restarts() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:3"]);
    let mut ws = s.control(&an, "ld9:3").await;
    let before = s.hwnd("ld9:3");
    s.config("ld9:3");
    assert_eq!(ws.video().await, "config");
    assert_eq!(s.post(&an, "/api/v1/instances/ld9:3/reboot", Value::Null).await.0, 202);
    let (_, first) = ws.next(&[0x07]).await;
    let (_, second) = ws.next(&[0x07]).await;
    let mut codes = [first[1], second[1]];
    codes.sort_unstable();
    assert_eq!(codes, [Code::LeaseLost as u8, Code::SourceChanged as u8]);
    eventually("a new session", || {
        let after = s.hwnd("ld9:3");
        after != before && s.media.log().iter().any(|l| l.starts_with(&format!("{after} start")))
    })
    .await;
    s.config("ld9:3");
    s.frame("ld9:3", true, "after");
    assert_eq!(ws.video().await, "config");
    assert_eq!(ws.video().await, "after");
}

#[tokio::test]
async fn everybody_sees_how_many_notifications_but_only_operators_read_them() {
    let s = server().await;
    let an = s.login("an", Role::Operator, &["ld9:2", "ld9:3"]);
    let khach = s.login("khach", Role::Viewer, &["ld9:3"]);
    let counts = async |who: &Login| {
        let (_, list) = s.get(who, "/api/v1/instances").await;
        let list = list.as_array().unwrap().iter();
        list.map(|i| i["notifications"].clone()).collect::<Vec<_>>()
    };
    let path = "/api/v1/instances/ld9:3/notifications";

    // Without ADB nobody knows, which is not the same as none.
    s.app.refresh_notifications().await;
    assert_eq!(counts(&an).await, [Value::Null, Value::Null]);
    assert_eq!(s.get(&an, path).await.0, StatusCode::NOT_IMPLEMENTED);

    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    s.app.refresh_notifications().await;
    assert_eq!(counts(&an).await, [json!(0), json!(2)]);
    assert_eq!(counts(&khach).await, [json!(2)]);
    let (status, list) = s.get(&an, path).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list[1]["title"], "Khiên sắp hết");
    assert_eq!(list[1]["at"], 1797994800);
    assert_eq!(s.get(&khach, path).await.0, StatusCode::FORBIDDEN);
    assert_eq!(s.get(&an, "/api/v1/instances/ld9:4/notifications").await.0, StatusCode::FORBIDDEN);

    s.app.ld.quit("ld9:3".parse().unwrap()).await.unwrap();
    s.app.ld.refresh().await;
    assert_eq!(counts(&khach).await, [Value::Null]);
    assert_eq!(s.get(&an, path).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn previews_are_no_viewers_and_never_choose_the_quality_of_a_viewer() {
    let s = server().await;
    let all: Vec<String> = (2..12).map(|i| format!("ld9:{i}")).collect();
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let an = s.login("an", Role::Operator, &ids);
    let mut previews = Vec::new();
    for id in &ids {
        let mut ws = s.open_as(&an, id, 2, 4).await;
        assert_eq!(ws.hello().await, (Code::Ok, false));
        previews.push(ws);
    }
    let hwnd = s.hwnd("ld9:2");
    s.logged(&format!("{hwnd} start Saver Cpu")).await;
    let (_, list) = s.get(&an, "/api/v1/instances").await;
    assert_eq!(list[0]["viewers"], 0);
    let (_, sessions) = s.get(&an, "/api/v1/sessions").await;
    assert_eq!(sessions["slots"], json!([]));

    // It only watches.
    previews[0].send(&TOUCH).await;
    previews[0].send(&[0x14, 4, 0]).await;

    let mut viewer = s.open_as(&an, "ld9:2", 1, 3).await;
    assert_eq!(viewer.hello().await, (Code::Ok, true));
    s.logged(&format!("{hwnd} quality FullHd Cpu")).await;
    // One more preview changes nothing, and the last viewer leaves the small picture behind.
    let mut late = s.open_as(&an, "ld9:2", 2, 1).await;
    late.hello().await;
    drop(viewer);
    s.logged(&format!("{hwnd} quality Saver Cpu")).await;
    let log = s.media.log();
    assert_eq!(log.iter().filter(|l| l.starts_with(&format!("{hwnd} quality"))).count(), 2);
    assert!(!log.iter().any(|l| l.contains("touch")));
}

#[tokio::test]
async fn a_macro_repeats_and_lets_people_touch() {
    let s = server().await;
    s.console.adb.store(true, std::sync::atomic::Ordering::Relaxed);
    let an = s.login("an", Role::Operator, &["ld9:2"]);
    let run = "/api/v1/instances/ld9:2/macros/run";
    for times in [json!(-1), json!(10000), json!("2")] {
        let (status, _) = s.post(&an, run, json!({"name": "Thợ xây", "times": times})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(s.post(&an, run, json!({"name": "Thợ xây", "times": 3})).await.0, 202);
    let (_, list) = s.get(&an, "/api/v1/instances").await;
    assert_eq!((&list[0]["macro_lap"], &list[0]["macro_times"]), (&json!(1), &json!(3)));

    let mut a = s.control(&an, "ld9:2").await;
    a.send(&TOUCH).await;
    // x 0.25 and y 0.5 of 1280x720
    let there = |events: &[u8]| {
        let at = |axis: u8, v: i32| {
            events.chunks(24).any(|e| e[18] == axis && e[20..24] == v.to_le_bytes())
        };
        at(0x35, 320) && at(0x36, 360)
    };
    eventually("the touch", || there(&s.console.touches.lock().unwrap())).await;
    assert!(!s.media.log().iter().any(|l| l.contains("touch")));

    // Without an end, until somebody stops it.
    let id = "ld9:2".parse().unwrap();
    let stop = "/api/v1/instances/ld9:2/macros/stop";
    assert_eq!(s.post(&an, stop, Value::Null).await.0, 202);
    eventually("the macro stops", || !s.app.macros.is_running(id)).await;
    assert_eq!(s.post(&an, run, json!({"name": "Thợ xây", "times": 0})).await.0, 202);
    let (_, list) = s.get(&an, "/api/v1/instances").await;
    assert_eq!((&list[0]["macro_lap"], &list[0]["macro_times"]), (&json!(1), &json!(0)));
    assert_eq!(s.post(&an, stop, Value::Null).await.0, 202);
    eventually("the endless macro stops", || !s.app.macros.is_running(id)).await;
}
