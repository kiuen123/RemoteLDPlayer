/**
 * Mock MyLDRemote server: the REST and WebSocket contract with made-up data, plus the built web client
 * under the strict CSP the real server should send. Run by Playwright; `node e2e/mock/server.ts` also works.
 */
import { createReadStream, existsSync, readFileSync, statSync } from 'node:fs';
import { type IncomingMessage, type ServerResponse, createServer } from 'node:http';
import { extname, join, normalize } from 'node:path';
import { type WebSocket, WebSocketServer } from 'ws';
import type { Uplink } from '../../src/app/core/protocol/codec.ts';
import { decodeUplink, encodeDownlink } from './wire.ts';

const root = join(import.meta.dirname, '../..');
const dist = join(root, 'dist/web-client/browser');
const code: Record<string, number> = JSON.parse(
  readFileSync(join(root, '../protocol/error-codes.json'), 'utf8'),
);
const port = Number(process.env['PORT'] ?? 4311);

export const CSP = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self'",
  'media-src blob:',
  "connect-src 'self'",
  "worker-src 'self'",
  "base-uri 'self'",
  "form-action 'self'",
  "frame-ancestors 'none'",
].join('; ');

const accounts = [
  { username: 'chu', password: 'mat-khau-test', totp: '123456', role: 'admin' },
  { username: 'an', password: 'mat-khau-test', totp: null, role: 'operator' },
  { username: 'khach', password: 'mat-khau-test', totp: null, role: 'viewer' },
];

interface Clip {
  codec: string;
  width: number;
  height: number;
  /** Base64 Annex-B access units; the first is an IDR with SPS and PPS. */
  frames: { key: boolean; data: string }[];
}

/** All state lives here so a test can start clean with POST /test/reset. */
function initialState() {
  const names = ['Thợ xây', 'Nông trại', 'Kho hàng', 'Đảo rồng', 'Tháp canh', 'Chợ đêm', 'Mỏ đá'];
  const instances = Array.from({ length: 14 }, (_, n) => {
    const profile = n < 9 ? 'ld9' : 'ld14';
    const index = n < 9 ? n : n - 9;
    return {
      id: `${profile}:${index}`,
      profile,
      index,
      name: `${names[n % 7]} ${n < 7 ? 1 : 2}`,
      state: n < 8 ? 'running' : n === 8 ? 'starting' : n === 9 ? 'queued' : 'stopped',
      width: 1280,
      height: 720,
      viewers: n === 1 ? 2 : 0,
      streaming: n === 1,
      lease_user: n === 1 ? 'an' : (null as string | null),
      macro_name: null as string | null,
      macro_lap: null as number | null,
      macro_times: null as number | null,
      // Only running instances that have ADB on can be asked.
      notifications: n < 8 && n !== 3 ? (n === 0 ? 2 : n === 2 ? 1 : 0) : null,
    };
  });
  return {
    sessions: new Map<string, string>(),
    tickets: new Map<string, string>(),
    instances,
    users: accounts.map((a, i) => ({
      id: i + 1,
      username: a.username,
      role: a.role,
      instances: a.role === 'admin' ? [] : ['ld9:0', 'ld9:1'],
    })),
    commands: [] as string[],
    uplink: [] as Uplink[],
    hits: {} as Record<string, number>,
    clip: null as Clip | null,
    helloResult: 0,
    hostOff: false,
    settings: { encoder: 'cpu', android: [] },
    groups: {
      source: 'ldmulti',
      ldmulti: [
        { name: 'Nông dân', instances: ['ld9:0', 'ld9:1', 'ld9:8'] },
        { name: 'Boss', instances: ['ld9:2', 'ld14:0'] },
      ],
      own: [] as { name: string; instances: string[] }[],
    },
    sockets: new Set<WebSocket>(),
    socketInstances: new Map<WebSocket, string>(),
  };
}

let state = initialState();

const server = createServer((req, res) => {
  handle(req, res).catch((error: unknown) => {
    console.error(error);
    fail(res, 500, 'INTERNAL');
  });
});

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body));
}

function fail(res: ServerResponse, status: number, name: string): void {
  json(res, status, { code: code[name], error: name });
}

async function read(req: IncomingMessage) {
  let text = '';
  for await (const chunk of req) text += chunk;
  return text ? JSON.parse(text) : null;
}

const sessionOf = (req: IncomingMessage) => /ldr_session=(\w+)/.exec(req.headers.cookie ?? '')?.[1];

async function handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
  const url = new URL(req.url!, `http://${req.headers.host}`);
  const path = decodeURIComponent(url.pathname);
  const route = `${req.method} ${path}`;
  if (path.startsWith('/test/')) return testHook(route, req, res);
  if (!path.startsWith('/api/')) return serveFile(path, res);

  if (state.hostOff) {
    res
      .writeHead(502, { 'content-type': 'text/html; charset=utf-8' })
      .end('<html><body>502 Bad Gateway</body></html>');
    return;
  }

  state.hits[path] = (state.hits[path] ?? 0) + 1;
  if (req.method !== 'GET' && req.headers.origin !== url.origin) return fail(res, 403, 'FORBIDDEN');
  const body = req.method === 'GET' ? null : await read(req);

  if (route === 'POST /api/v1/auth/login') {
    const account = accounts.find((a) => a.username === body.username);
    if (body.client !== 'web' || account?.password !== body.password) {
      return fail(res, 401, 'UNAUTHORIZED');
    }
    if (account!.totp && !body.totp) return fail(res, 401, 'TOTP_REQUIRED');
    if (account!.totp && account!.totp !== body.totp) return fail(res, 401, 'UNAUTHORIZED');
    const id = crypto.randomUUID().replaceAll('-', '');
    state.sessions.set(id, account!.username);
    res.setHeader(
      'set-cookie',
      `ldr_session=${id}; Max-Age=${body.remember ? 2592000 : 43200}; HttpOnly; SameSite=Strict; Path=/`,
    );
    return json(res, 200, { user: state.users.find((u) => u.username === account!.username) });
  }

  const user = state.users.find((u) => u.username === state.sessions.get(sessionOf(req) ?? ''));
  if (!user) return fail(res, 401, 'UNAUTHORIZED');
  const visible = state.instances.filter(
    (i) => user.role === 'admin' || user.instances.includes(i.id),
  );

  const macroRoute = /^\/api\/v1\/instances\/([^/]+)\/macros\/(run|stop)$/.exec(path);
  if (macroRoute) {
    const instance = visible.find((i) => i.id === macroRoute[1])!;
    const run = macroRoute[2] === 'run';
    if (user.role === 'viewer') return fail(res, 403, 'FORBIDDEN');
    if (run) {
      const times = body.times ?? 1;
      if (typeof times !== 'number' || !Number.isInteger(times) || times < 0 || times > 9999) {
        return fail(res, 400, 'BAD_REQUEST');
      }
      if (instance.id === 'ld9:3') return fail(res, 501, 'ACTION_UNSUPPORTED'); // ADB is off
      state.commands.push(`run ${instance.id} ${body.name}${times !== 1 ? ` x${times}` : ''}`);
      instance.macro_name = body.name;
      instance.macro_lap = 1;
      instance.macro_times = times;
      for (const s of state.sockets) {
        if (state.socketInstances.get(s) === instance.id) {
          s.send(encodeDownlink(status('MACRO_RUNNING')));
        }
      }
    } else {
      state.commands.push(`stop ${instance.id}`);
      instance.macro_name = null;
      instance.macro_lap = null;
      instance.macro_times = null;
      for (const s of state.sockets) {
        if (state.socketInstances.get(s) === instance.id) {
          s.send(encodeDownlink(status('MACRO_ENDED', 1)));
        }
      }
    }
    res.writeHead(202).end();
    return;
  }

  const instanceRoute = /^\/api\/v1\/instances\/([^/]+)\/(\w+)$/.exec(path);
  if (instanceRoute) {
    const instance = visible.find((i) => i.id === instanceRoute[1]);
    const verb = instanceRoute[2];
    if (!instance) return fail(res, 404, 'NOT_FOUND');
    if (verb === 'thumbnail') {
      if (instance.state !== 'running') return fail(res, 404, 'INSTANCE_NOT_RUNNING');
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 180"><rect width="320" height="180" fill="#1d4ed8"/><rect y="120" width="320" height="60" fill="#102a71"/><circle cx="${60 + instance.index * 24}" cy="90" r="36" fill="#e8f0fe"/></svg>`;
      res.writeHead(200, { 'content-type': 'image/svg+xml' }).end(svg);
      return;
    }
    if (verb === 'macros') {
      return json(res, 200, [
        { name: 'Thợ xây speed run', duration_ms: 95000 },
        // Only one of the two versions has this one.
        ...(instance.profile === 'ld9' ? [{ name: 'Nhận quà hằng ngày', duration_ms: 12000 }] : []),
      ]);
    }
    if (user.role === 'viewer') return fail(res, 403, 'FORBIDDEN');
    if (verb === 'notifications') {
      const at = 1797994800;
      const app = 'com.example.game';
      return json(
        res,
        200,
        [
          { package: app, title: 'Khiên sắp hết', text: '<b>Còn</b> 30 phút\nVào ngay', at },
          { package: app, title: '', text: 'Quân đã sẵn sàng', at: null },
        ].slice(0, instance.notifications ?? 0),
      );
    }
    state.commands.push(`${verb} ${instance.id}`);
    instance.state = verb === 'quit' ? 'stopped' : 'starting';
    res.writeHead(202).end();
    return;
  }

  switch (route) {
    case 'POST /api/v1/auth/logout':
      state.sessions.delete(sessionOf(req)!);
      res.writeHead(204).end();
      return;
    case 'POST /api/v1/auth/password':
      if (body.current !== 'mat-khau-test') return fail(res, 403, 'FORBIDDEN');
      res.writeHead(204).end();
      return;
    case 'GET /api/v1/auth/me':
      return json(res, 200, user);
    case 'GET /api/v1/instances':
      return json(res, 200, visible);
    case 'GET /api/v1/sessions': {
      const slots = visible.filter((i) => i.viewers > 0);
      return json(res, 200, {
        slots: slots.map((i) => ({
          instance_id: i.id,
          viewers: i.viewers,
          lease_user: i.lease_user,
          fps: 30,
          bitrate_kbps: 1850,
          encoder: 'cpu',
        })),
      });
    }
    case 'GET /api/v1/groups':
      return json(res, 200, state.groups);
    case 'PUT /api/v1/groups':
      Object.assign(state.groups, body);
      res.writeHead(204).end();
      return;
    case 'GET /api/v1/system/metrics':
      return json(res, 200, {
        cpu_percent: 41.6,
        ram_used_mb: 24371,
        ram_total_mb: 65536,
        vram_used_mb: 5222,
        vram_total_mb: 8192,
      });
    case 'POST /api/v1/ws-ticket': {
      if (!visible.some((i) => i.id === body.instance_id)) return fail(res, 404, 'NOT_FOUND');
      const ticket = crypto.randomUUID();
      state.tickets.set(ticket, `${user.username} ${body.instance_id}`);
      return json(res, 200, { ticket, expires_in: 30 });
    }
  }

  if (user.role !== 'admin') return fail(res, 403, 'FORBIDDEN');
  const id = Number(/^\/api\/v1\/users\/(\d+)/.exec(path)?.[1]);
  if (route === 'GET /api/v1/settings') return json(res, 200, state.settings);
  if (route === 'PUT /api/v1/settings') {
    state.settings = body;
    res.writeHead(204).end();
    return;
  }
  if (route === 'GET /api/v1/users') return json(res, 200, state.users);
  if (route === 'POST /api/v1/users') {
    const created = {
      id: state.users.length + 1,
      username: body.username,
      role: body.role,
      instances: body.instances,
    };
    state.users.push(created);
    return json(res, 201, created);
  }
  if (route === `PUT /api/v1/users/${id}/instances`) {
    state.users.find((u) => u.id === id)!.instances = body.instances;
  } else if (route === `DELETE /api/v1/users/${id}`) {
    state.users = state.users.filter((u) => u.id !== id);
  } else if (route.startsWith('DELETE /api/v1/sessions/leases/')) {
    state.instances.find((i) => i.id === path.split('/').at(-1))!.lease_user = null;
  } else if (route === 'GET /api/v1/audit') {
    return json(res, 200, [
      { id: 2, at: 1798080000, username: 'an', action: 'launch', target: 'ld9:0', ok: true },
      { id: 1, at: 1798079000, username: null, action: 'login', target: null, ok: false },
    ]);
  } else {
    return fail(res, 404, 'NOT_FOUND');
  }
  res.writeHead(204).end();
}

/** What tests use to steer and inspect the mock. Not part of the contract. */
async function testHook(route: string, req: IncomingMessage, res: ServerResponse): Promise<void> {
  const body = await read(req);
  switch (route) {
    case 'POST /test/reset':
      state.sockets.forEach((s) => s.terminate());
      state = initialState();
      break;
    case 'POST /test/clip':
      state.clip = body;
      break;
    case 'POST /test/hello-result':
      state.helloResult = code[body.name];
      break;
    case 'POST /test/status':
      for (const s of state.sockets) s.send(encodeDownlink(status(body.name)));
      break;
    case 'POST /test/raw':
      for (const s of state.sockets) s.send(Buffer.from(body.hex, 'hex'));
      break;
    case 'POST /test/drop':
      state.sockets.forEach((s) => s.terminate());
      break;
    case 'POST /test/free':
      state.instances.find((i) => i.id === body.id)!.lease_user = null;
      break;
    case 'POST /test/expire':
      state.sessions.clear();
      break;
    case 'POST /test/host-off':
      state.hostOff = !!body.off;
      break;
    case 'GET /test/log':
      return json(res, 200, {
        commands: state.commands,
        uplink: state.uplink,
        hits: state.hits,
        users: state.users,
        instances: state.instances,
        settings: state.settings,
        groups: state.groups,
      });
  }
  json(res, 200, {});
}

function serveFile(path: string, res: ServerResponse): void {
  let file = join(dist, normalize(path));
  if (!file.startsWith(dist) || !existsSync(file) || !statSync(file).isFile()) {
    if (extname(path)) {
      res.writeHead(404).end();
      return;
    }
    file = join(dist, 'index.html');
  }
  const types: Record<string, string> = {
    '.html': 'text/html; charset=utf-8',
    '.js': 'text/javascript; charset=utf-8',
    '.css': 'text/css; charset=utf-8',
    '.svg': 'image/svg+xml',
  };
  res.writeHead(200, {
    'content-type': types[extname(file)] ?? 'application/octet-stream',
    'content-security-policy': CSP,
    'x-content-type-options': 'nosniff',
  });
  createReadStream(file).pipe(res);
}

// ---- WebSocket ----

const status = (name: string, arg = 0) => ({ type: 'status', code: code[name], arg }) as const;
const wss = new WebSocketServer({ noServer: true });

server.on('upgrade', (req, socket, head) => {
  const url = new URL(req.url!, 'http://localhost');
  const id = decodeURIComponent(url.pathname.slice('/ws/'.length));
  const ticket = url.searchParams.get('ticket') ?? '';
  const [username, bound] = (state.tickets.get(ticket) ?? '').split(' ');
  state.tickets.delete(ticket);
  if (!username || bound !== id) {
    socket.end('HTTP/1.1 401 Unauthorized\r\n\r\n');
    return;
  }
  wss.handleUpgrade(req, socket, head, (ws) => stream(ws, id, username));
});

function stream(ws: WebSocket, id: string, username: string): void {
  const mine = state;
  const instance = mine.instances.find((i) => i.id === id)!;
  mine.sockets.add(ws);
  mine.socketInstances.set(ws, id);
  let timer: NodeJS.Timeout | undefined;
  let seconds: NodeJS.Timeout | undefined;
  let greeted = false;
  let preview = false;
  let frame = 0;
  let sent = 0;
  let preset = 1;
  const send = (m: Parameters<typeof encodeDownlink>[0]) => ws.send(encodeDownlink(m));
  const holds = () => !preview && instance.lease_user === username;

  /** As the server does: whoever acts first gets the control. */
  const act = () => {
    const role = accounts.find((a) => a.username === username)!.role;
    if (holds()) return true;
    if (role === 'viewer' || instance.lease_user) {
      send(status(role === 'viewer' ? 'FORBIDDEN' : 'LEASE_HELD_BY_OTHER'));
      return false;
    }
    instance.lease_user = username;
    send(status('LEASE_GRANTED'));
    return true;
  };

  const config = () => {
    const clip = mine.clip;
    if (!clip) return;
    frame = 0;
    send({
      type: 'config',
      width: clip.width,
      height: clip.height,
      fps: preset === 2 || preset === 4 ? 60 : 30,
      codec: clip.codec,
      annexb: new Uint8Array(),
    });
  };
  const nextFrame = () => {
    const clip = mine.clip;
    if (!clip) return;
    const { key, data } = clip.frames[frame];
    frame = (frame + 1) % clip.frames.length;
    send({
      type: key ? 'idr' : 'p_frame',
      pts_us: Math.round((sent++ * 1e6) / 30),
      annexb: Buffer.from(data, 'base64'),
    });
  };

  ws.on('message', (data: Buffer) => {
    let m: Uplink;
    try {
      m = decodeUplink(new Uint8Array(data));
      if (!greeted && m.type !== 'hello') throw new Error('Hello must come first');
    } catch {
      ws.close(1002);
      return;
    }
    mine.uplink.push(m);
    switch (m.type) {
      case 'hello':
        greeted = true;
        preview = m.mode === 2;
        if (!preview) instance.viewers++;
        send({
          type: 'server_hello',
          proto: 1,
          result: mine.helloResult,
          lease: 0,
          preset: m.preset,
          encoder: m.encoder,
          width: mine.clip?.width ?? 1280,
          height: mine.clip?.height ?? 720,
        });
        if (mine.helloResult) {
          ws.close(1008);
          return;
        }
        if (m.mode === 1) act();
        preset = m.preset;
        config();
        timer = setInterval(nextFrame, 1000 / 30);
        seconds = setInterval(
          () =>
            send({
              type: 'stats',
              fps_x10: 300,
              bitrate_kbps: 1850,
              dropped: 0,
              encoder: 1,
              viewers: instance.viewers,
            }),
          1000,
        );
        break;
      case 'ping':
        send({ type: 'pong', client_time: m.client_time });
        break;
      case 'keyframe_request':
        frame = 0;
        break;
      case 'lease':
        if (m.act === 1) {
          if (holds()) {
            instance.lease_user = null;
            send(status('LEASE_LOST'));
          }
        } else {
          act();
        }
        break;
      case 'touch':
      case 'key':
        if (m.act === 0) act();
        break;
      case 'quality':
        if (!act()) break;
        preset = m.preset;
        send(status('QUALITY_CHANGED', (m.preset << 8) | m.encoder));
        config();
        break;
      case 'action':
      case 'macro':
        send({
          type: 'action_result',
          req_id: m.req_id,
          result: act() ? 0 : code['LEASE_HELD_BY_OTHER'],
        });
        if (m.type === 'macro' && holds())
          send(status(m.act === 1 ? 'MACRO_RUNNING' : 'MACRO_ENDED', 1));
    }
  });
  ws.on('close', () => {
    clearInterval(timer);
    clearInterval(seconds);
    mine.sockets.delete(ws);
    mine.socketInstances.delete(ws);
    if (greeted && !preview) instance.viewers--;
    if (holds()) instance.lease_user = null;
  });
}

server.listen(port, '127.0.0.1', () => console.log(`mock server on http://127.0.0.1:${port}`));
