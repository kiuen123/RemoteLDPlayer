import {
  type ConfigMessage,
  type VideoMessage,
  decodeDownlink,
  encodeUplink,
} from '../core/protocol/codec';
import { TIMESCALE, initSegment, mediaSegment } from './fmp4';
import { FrameGate } from './frame-gate';
import type { FromWorker, ToWorker } from './stream-messages';

const PING_MS = 5000;
/** The server sends Stats every second, so this much silence means the connection is dead. */
const SILENCE_MS = 15000;
const MAX_DECODER_FAILURES = 5;
/** After this many pictures in a row the <video> plays well, and earlier failures are forgotten. */
const GOOD_FRAGMENTS = 300;

/**
 * A fragment says it lasts this long, so the <video> keeps its clock running until the next picture
 * comes. That one cuts it short.
 */
const FRAGMENT_LASTS = TIMESCALE;

const post = (message: FromWorker, transfer: Transferable[] = []) =>
  self.postMessage(message, { transfer });

let context: OffscreenCanvasRenderingContext2D | null = null;
let socket: WebSocket | null = null;
let timers: ReturnType<typeof setInterval>[] = [];
let lastMessageAt = 0;

let decoder: VideoDecoder | null = null;
let config: VideoDecoderConfig | null = null;
let gate = new FrameGate();
let hardware: HardwareAcceleration = 'prefer-hardware';
let failures = 0;

/** Set when a <video> plays the stream and nothing is decoded here. */
let fragments: { size: { width: number; height: number } | null; count: number } | null = null;
let fragmentTime = 0;
let lastPts = 0;

let newest: VideoFrame | null = null;
let drawPending = false;
let drawn = 0;
let pictureShown = false;

// ---- drawing: every frame is decoded, only the newest one is drawn ----

function onFrame(frame: VideoFrame): void {
  failures = 0;
  newest?.close();
  newest = frame;
  if (drawPending) return;
  drawPending = true;
  requestAnimationFrame(draw);
}

function draw(): void {
  drawPending = false;
  const frame = newest;
  newest = null;
  if (!frame) return;
  if (context) {
    const { canvas } = context;
    if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
      canvas.width = frame.displayWidth;
      canvas.height = frame.displayHeight;
    }
    context.drawImage(frame, 0, 0);
    drawn++;
    if (!pictureShown) {
      pictureShown = true;
      post({ type: 'picture' });
    }
  }
  frame.close();
}

// ---- decoding ----

function closeDecoder(): void {
  if (decoder && decoder.state !== 'closed') decoder.close();
  decoder = null;
  newest?.close();
  newest = null;
}

function openDecoder(): void {
  closeDecoder();
  if (!config) return;
  const mine = new VideoDecoder({
    output: (frame) => (decoder === mine ? onFrame(frame) : frame.close()),
    error: () => {
      if (decoder === mine) onDecoderError();
    },
  });
  decoder = mine;
  mine.configure({ ...config, hardwareAcceleration: hardware });
}

function onDecoderError(): void {
  failures++;
  hardware = 'no-preference';
  if (failures > MAX_DECODER_FAILURES) {
    disconnect();
    post({ type: 'undecodable' });
    return;
  }
  restart();
  openDecoder();
}

function restart(): void {
  gate.needKey();
  if (gate.requestDue(performance.now())) requestKeyframe();
}

function onFragment(m: VideoMessage): void {
  if (!fragments?.size) return;
  const isKey = m.type === 'idr';
  const decision = gate.accept(isKey, 0, performance.now());
  if (decision.requestKeyframe) requestKeyframe();
  if (!decision.decode) return;
  let init: ReturnType<typeof initSegment> = null;
  if (!fragments.count) {
    const { width, height } = fragments.size;
    init = isKey ? initSegment(m.annexb, width, height) : null;
    if (!init) return;
    fragmentTime = 0;
  } else {
    // A longer gap would make the browser wait for the next IDR.
    fragmentTime += Math.min(Math.max(m.pts_us - lastPts, 1000), FRAGMENT_LASTS);
  }
  lastPts = m.pts_us;
  const media = mediaSegment(++fragments.count, isKey, fragmentTime, FRAGMENT_LASTS, m.annexb);
  const time = fragmentTime / TIMESCALE;
  if (fragments.count === GOOD_FRAGMENTS) failures = 0;
  if (init)
    post({ type: 'fragment', data: init.data, time, codec: init.codec }, [init.data.buffer]);
  post({ type: 'fragment', data: media, time, key: isKey }, [media.buffer]);
}

function requestKeyframe(): void {
  send(encodeUplink({ type: 'keyframe_request' }).buffer);
}

function onConfig(m: ConfigMessage): void {
  if (fragments) {
    fragments = { size: { width: m.width, height: m.height }, count: 0 };
    gate.needKey();
    return;
  }
  // Annex-B carries SPS and PPS in the stream, so there is no `description`.
  config = {
    codec: m.codec,
    codedWidth: m.width,
    codedHeight: m.height,
    // The stream does not say so itself, and a guess goes wrong for small pictures.
    colorSpace: { primaries: 'bt709', transfer: 'bt709', matrix: 'bt709', fullRange: false },
    optimizeForLatency: true,
  };
  gate.needKey();
  openDecoder();
}

function onVideo(m: VideoMessage): void {
  if (fragments) {
    onFragment(m);
    return;
  }
  if (!decoder) return;
  const isKey = m.type === 'idr';
  const decision = gate.accept(isKey, decoder.decodeQueueSize, performance.now());
  if (decision.requestKeyframe) requestKeyframe();
  if (!decision.decode) return;
  if (decision.reset) openDecoder();
  try {
    decoder.decode(
      new EncodedVideoChunk({
        type: isKey ? 'key' : 'delta',
        timestamp: m.pts_us,
        data: m.annexb as BufferSource,
      }),
    );
  } catch {
    onDecoderError();
  }
}

// ---- connection ----

function send(data: ArrayBuffer): void {
  if (socket?.readyState === WebSocket.OPEN) socket.send(data);
}

function ping(): void {
  // Whole microseconds, so the value survives the u64 round trip.
  send(encodeUplink({ type: 'ping', client_time: Math.round(performance.now() * 1000) }).buffer);
}

/** Drops the connection without waiting for the close handshake of a peer that may be gone. */
function disconnect(): void {
  const old = socket;
  socket = null;
  old?.close();
  timers.forEach(clearInterval);
  timers = [];
  closeDecoder();
  config = null;
  if (fragments) fragments = { size: null, count: 0 };
}

function connect(url: string, hello: ArrayBuffer): void {
  disconnect();
  gate = new FrameGate();
  failures = 0;
  drawn = 0;
  pictureShown = false;
  const mine = new WebSocket(url);
  mine.binaryType = 'arraybuffer';
  socket = mine;
  lastMessageAt = performance.now();
  let fpsAt = lastMessageAt;

  const lost = () => {
    if (socket !== mine) return;
    disconnect();
    post({ type: 'closed' });
  };
  mine.onopen = () => {
    if (socket !== mine) return;
    mine.send(hello);
    ping();
  };
  mine.onmessage = (event: MessageEvent<ArrayBuffer>) => {
    if (socket !== mine) return;
    lastMessageAt = performance.now();
    try {
      onMessage(new Uint8Array(event.data));
    } catch {
      lost(); // malformed message: start over with a clean connection
    }
  };
  mine.onclose = lost;

  timers = [
    setInterval(ping, PING_MS),
    setInterval(() => {
      const now = performance.now();
      if (now - lastMessageAt > SILENCE_MS) {
        lost();
        return;
      }
      post({ type: 'fps', fps: Math.round((drawn * 1000) / (now - fpsAt)) });
      drawn = 0;
      fpsAt = now;
    }, 1000),
  ];
}

function onMessage(bytes: Uint8Array): void {
  const m = decodeDownlink(bytes);
  if (!m) return;
  switch (m.type) {
    case 'idr':
    case 'p_frame':
      onVideo(m);
      return;
    case 'pong':
      post({ type: 'rtt', ms: Math.max(0, performance.now() - m.client_time / 1000) });
      return;
    case 'config':
      onConfig(m);
      post({ type: 'message', message: { ...m, annexb: new Uint8Array() } });
      return;
    default:
      post({ type: 'message', message: m });
  }
}

/** Asked once, before the first connection, because the answer is async and frames are not. */
let ready: Promise<void> = Promise.resolve();

async function checkDecoder(): Promise<void> {
  try {
    const { supported } = await VideoDecoder.isConfigSupported({
      codec: 'avc1.42E01F',
      codedWidth: 1280,
      codedHeight: 720,
      optimizeForLatency: true,
      hardwareAcceleration: hardware,
    });
    if (!supported) hardware = 'no-preference';
  } catch {
    hardware = 'no-preference';
  }
}

let latestConnect = 0;

self.onmessage = async ({ data }: MessageEvent<ToWorker>) => {
  switch (data.type) {
    case 'canvas':
      hardware = data.decoder === 'gpu' ? 'prefer-hardware' : 'prefer-software';
      context = data.canvas.getContext('2d', {
        alpha: false,
        desynchronized: true,
        willReadFrequently: data.decoder === 'cpu', // keeps the canvas itself in memory
      });
      ready = checkDecoder();
      break;
    case 'fragments':
      fragments = { size: null, count: 0 };
      break;
    case 'broken':
      if (!fragments) break;
      if (++failures > MAX_DECODER_FAILURES) {
        disconnect();
        post({ type: 'undecodable' });
        break;
      }
      fragments.count = 0;
      restart();
      break;
    case 'connect': {
      const mine = ++latestConnect;
      await ready;
      if (mine === latestConnect) connect(data.url, data.hello);
      break;
    }
    case 'send':
      send(data.data);
      break;
    case 'close':
      latestConnect++;
      disconnect();
      break;
  }
};
