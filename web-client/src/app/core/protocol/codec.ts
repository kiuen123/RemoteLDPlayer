/** Binary protocol version 1. The contract is protocol/binary-stream-spec.md. */

/** Same numbers as protocol/error-codes.json; codec.spec.ts compares the two. */
export const Code = {
  OK: 0,
  BAD_REQUEST: 1,
  UNAUTHORIZED: 2,
  FORBIDDEN: 3,
  NOT_FOUND: 4,
  RATE_LIMITED: 5,
  INTERNAL: 6,
  TOTP_REQUIRED: 7,
  PROTOCOL_VERSION: 10,
  LEASE_HELD_BY_OTHER: 13,
  LEASE_REQUIRED: 14,
  LEASE_GRANTED: 15,
  LEASE_LOST: 16,
  INSTANCE_NOT_RUNNING: 20,
  WINDOW_MINIMIZED: 21,
  SOURCE_CHANGED: 22,
  CAPTURE_FAILED: 23,
  ACTION_UNSUPPORTED: 24,
  LDCONSOLE_FAILED: 25,
  QUALITY_CHANGED: 26,
  MACRO_RUNNING: 27,
  MACRO_ENDED: 28,
} as const;

export const PROTOCOL_VERSION = 1;
const MAX_TEXT_BYTES = 1024;
const HEADER_BYTES = 13;

export type Uplink =
  | {
      type: 'touch';
      act: 0 | 1 | 2 | 3;
      pointer_id: number;
      x: number;
      y: number;
      pressure: number;
    }
  | { type: 'scroll'; x: number; y: number; dx: number; dy: number }
  | { type: 'key'; act: 0 | 1; scancode: number }
  | { type: 'text'; text: string }
  | { type: 'quality'; preset: number; encoder: number }
  | {
      type: 'hello';
      proto: number;
      mode: 0 | 1 | 2;
      preset: number;
      encoder: number;
      view_w: number;
      view_h: number;
    }
  | { type: 'keyframe_request' }
  | { type: 'ping'; client_time: number }
  | { type: 'lease'; act: 0 | 1 }
  | { type: 'action'; req_id: number; action: number }
  | { type: 'macro'; act: 0 | 1; req_id: number; name: string };

export type VideoMessage = { type: 'idr' | 'p_frame'; pts_us: number; annexb: Uint8Array };
export type ConfigMessage = {
  type: 'config';
  width: number;
  height: number;
  fps: number;
  codec: string;
  annexb: Uint8Array;
};
export type StatsMessage = {
  type: 'stats';
  fps_x10: number;
  bitrate_kbps: number;
  dropped: number;
  encoder: number;
  viewers: number;
};
export type ServerHelloMessage = {
  type: 'server_hello';
  proto: number;
  result: number;
  lease: number;
  preset: number;
  encoder: number;
  width: number;
  height: number;
};
export type StatusMessage = { type: 'status'; code: number; arg: number };
export type Downlink =
  | VideoMessage
  | ConfigMessage
  | StatsMessage
  | ServerHelloMessage
  | StatusMessage
  | { type: 'pong'; client_time: number }
  | { type: 'action_result'; req_id: number; result: number };

const utf8 = new TextEncoder();
const ascii = new TextDecoder('ascii');

function message(code: number, length: number): DataView<ArrayBuffer> {
  const view = new DataView(new ArrayBuffer(length));
  view.setUint8(0, code);
  return view;
}

function finite(value: number): number {
  if (!Number.isFinite(value)) throw new RangeError('coordinate is not finite');
  return value;
}

export function encodeUplink(m: Uplink): Uint8Array<ArrayBuffer> {
  const view = write(m);
  return new Uint8Array(view.buffer);
}

function write(m: Uplink): DataView<ArrayBuffer> {
  switch (m.type) {
    case 'touch': {
      const v = message(0x10, 14);
      v.setUint8(1, m.act);
      v.setUint16(2, m.pointer_id);
      v.setFloat32(4, finite(m.x));
      v.setFloat32(8, finite(m.y));
      v.setUint16(12, m.pressure);
      return v;
    }
    case 'scroll': {
      const v = message(0x11, 14);
      v.setFloat32(2, finite(m.x));
      v.setFloat32(6, finite(m.y));
      v.setInt16(10, m.dx);
      v.setInt16(12, m.dy);
      return v;
    }
    case 'key': {
      const v = message(0x12, 4);
      v.setUint8(1, m.act);
      v.setUint16(2, m.scancode);
      return v;
    }
    case 'text': {
      const bytes = utf8.encode(m.text);
      if (bytes.length < 1 || bytes.length > MAX_TEXT_BYTES) {
        throw new RangeError('text must be 1 to 1024 bytes');
      }
      const v = message(0x13, 3 + bytes.length);
      v.setUint16(1, bytes.length);
      new Uint8Array(v.buffer).set(bytes, 3);
      return v;
    }
    case 'quality': {
      const v = message(0x14, 3);
      v.setUint8(1, m.preset);
      v.setUint8(2, m.encoder);
      return v;
    }
    case 'hello': {
      const v = message(0x15, 10);
      v.setUint16(1, m.proto);
      v.setUint8(3, m.mode);
      v.setUint8(4, m.preset);
      v.setUint8(5, m.encoder);
      v.setUint16(6, m.view_w);
      v.setUint16(8, m.view_h);
      return v;
    }
    case 'keyframe_request':
      return message(0x16, 1);
    case 'ping': {
      const v = message(0x17, 9);
      v.setBigUint64(1, BigInt(m.client_time));
      return v;
    }
    case 'lease': {
      const v = message(0x18, 2);
      v.setUint8(1, m.act);
      return v;
    }
    case 'action': {
      const v = message(0x19, 5);
      v.setUint16(1, m.req_id);
      v.setUint16(3, m.action);
      return v;
    }
    case 'macro': {
      const bytes = utf8.encode(m.name);
      if (bytes.length > 255) throw new RangeError('macro name is longer than 255 bytes');
      const v = message(0x1a, 6 + bytes.length);
      v.setUint8(1, m.act);
      v.setUint16(2, m.req_id);
      v.setUint16(4, bytes.length);
      new Uint8Array(v.buffer).set(bytes, 6);
      return v;
    }
  }
}

/** Returns null for reserved or unknown types. Throws when the message is malformed. */
export function decodeDownlink(bytes: Uint8Array): Downlink | null {
  if (bytes.length < HEADER_BYTES) throw new RangeError('downlink header is incomplete');
  const head = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
  const pts_us = Number(head.getBigUint64(1));
  const length = head.getUint32(9);
  if (length !== bytes.length - HEADER_BYTES) throw new RangeError('downlink length is wrong');
  const payload = bytes.subarray(HEADER_BYTES);
  const p = new DataView(payload.buffer, payload.byteOffset, length);
  const exactly = (n: number) => {
    if (length !== n) throw new RangeError('downlink payload size is wrong');
  };

  switch (bytes[0]) {
    case 0x01: {
      const start = 6 + p.getUint8(5);
      if (length < start) throw new RangeError('config codec is cut off');
      return {
        type: 'config',
        width: p.getUint16(0),
        height: p.getUint16(2),
        fps: p.getUint8(4),
        codec: ascii.decode(payload.subarray(6, start)),
        annexb: payload.subarray(start),
      };
    }
    case 0x02:
      return { type: 'idr', pts_us, annexb: payload };
    case 0x03:
      return { type: 'p_frame', pts_us, annexb: payload };
    case 0x05:
      exactly(12);
      return {
        type: 'stats',
        fps_x10: p.getUint16(0),
        bitrate_kbps: p.getUint32(2),
        dropped: p.getUint32(6),
        encoder: p.getUint8(10),
        viewers: p.getUint8(11),
      };
    case 0x06:
      exactly(11);
      return {
        type: 'server_hello',
        proto: p.getUint16(0),
        result: p.getUint16(2),
        lease: p.getUint8(4),
        preset: p.getUint8(5),
        encoder: p.getUint8(6),
        width: p.getUint16(7),
        height: p.getUint16(9),
      };
    case 0x07:
      exactly(6);
      return { type: 'status', code: p.getUint16(0), arg: p.getUint32(2) };
    case 0x08:
      exactly(8);
      return { type: 'pong', client_time: Number(p.getBigUint64(0)) };
    case 0x0a:
      exactly(4);
      return { type: 'action_result', req_id: p.getUint16(0), result: p.getUint16(2) };
    default:
      return null;
  }
}

/** Splits text into pieces that each fit one Text message, never inside a character. */
export function splitText(text: string): string[] {
  const parts: string[] = [];
  let part = '';
  let size = 0;
  for (const char of text) {
    const n = utf8.encode(char).length;
    if (size + n > MAX_TEXT_BYTES) {
      parts.push(part);
      part = '';
      size = 0;
    }
    part += char;
    size += n;
  }
  if (part) parts.push(part);
  return parts;
}
