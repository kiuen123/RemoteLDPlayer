/** Server side of the binary protocol for the mock server. Written apart from the client codec on purpose. */
import type { Downlink, Uplink } from '../../src/app/core/protocol/codec';

function fail(why: string): never {
  throw new RangeError(why);
}

function oneOf(value: number, max: number): number {
  return value <= max ? value : fail('unknown enum value');
}

export function decodeUplink(b: Uint8Array): Uplink {
  if (b.length === 0) fail('empty');
  const v = new DataView(b.buffer, b.byteOffset, b.length);
  const size = (n: number) => b.length === n || fail('wrong length');
  const float = (at: number) => {
    const f = v.getFloat32(at);
    return Number.isFinite(f) ? f : fail('float is not finite');
  };
  const text = (at: number) =>
    new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(b.subarray(at));

  switch (b[0]) {
    case 0x10:
      size(14);
      return {
        type: 'touch',
        act: oneOf(v.getUint8(1), 3) as 0,
        pointer_id: v.getUint16(2),
        x: float(4),
        y: float(8),
        pressure: v.getUint16(12),
      };
    case 0x11:
      size(14);
      oneOf(v.getUint8(1), 0);
      return { type: 'scroll', x: float(2), y: float(6), dx: v.getInt16(10), dy: v.getInt16(12) };
    case 0x12:
      size(4);
      return { type: 'key', act: oneOf(v.getUint8(1), 1) as 0, scancode: v.getUint16(2) };
    case 0x13: {
      if (b.length < 4) fail('too short');
      const n = v.getUint16(1);
      if (n < 1 || n > 1024) fail('text length');
      size(3 + n);
      return { type: 'text', text: text(3) };
    }
    case 0x14:
      size(3);
      return {
        type: 'quality',
        preset: oneOf(v.getUint8(1), 4),
        encoder: oneOf(v.getUint8(2), 2),
      };
    case 0x15:
      size(10);
      return {
        type: 'hello',
        proto: v.getUint16(1),
        mode: oneOf(v.getUint8(3), 2) as 0,
        preset: oneOf(v.getUint8(4), 4),
        encoder: oneOf(v.getUint8(5), 2),
        view_w: v.getUint16(6),
        view_h: v.getUint16(8),
      };
    case 0x16:
      size(1);
      return { type: 'keyframe_request' };
    case 0x17:
      size(9);
      return { type: 'ping', client_time: Number(v.getBigUint64(1)) };
    case 0x18:
      size(2);
      return { type: 'lease', act: oneOf(v.getUint8(1), 1) as 0 };
    case 0x19: {
      size(5);
      const action = v.getUint16(3);
      if (action < 1 || action > 6) fail('unknown action');
      return { type: 'action', req_id: v.getUint16(1), action };
    }
    case 0x1a: {
      if (b.length < 6) fail('too short');
      const n = v.getUint16(4);
      if (n > 255) fail('macro name length');
      size(6 + n);
      return {
        type: 'macro',
        act: oneOf(v.getUint8(1), 1) as 0,
        req_id: v.getUint16(2),
        name: text(6),
      };
    }
    default:
      return fail('unknown code');
  }
}

const CODES = {
  config: 0x01,
  idr: 0x02,
  p_frame: 0x03,
  stats: 0x05,
  server_hello: 0x06,
  status: 0x07,
  pong: 0x08,
  action_result: 0x0a,
};

export function encodeDownlink(m: Downlink): Uint8Array {
  const payload = body(m);
  const out = new Uint8Array(13 + payload.length);
  const v = new DataView(out.buffer);
  v.setUint8(0, CODES[m.type]);
  v.setBigUint64(1, 'pts_us' in m ? BigInt(m.pts_us) : 0n);
  v.setUint32(9, payload.length);
  out.set(payload, 13);
  return out;
}

/** Writes [bytes, value] pairs big-endian. */
function pack(...fields: [size: 1 | 2 | 4 | 8, value: number][]): number[] {
  return fields.flatMap(([size, value]) => {
    const v = new DataView(new ArrayBuffer(8));
    v.setBigUint64(0, BigInt(value));
    return [...new Uint8Array(v.buffer).slice(8 - size)];
  });
}

function body(m: Downlink): Uint8Array {
  switch (m.type) {
    case 'idr':
    case 'p_frame':
      return m.annexb;
    case 'config': {
      const codec = new TextEncoder().encode(m.codec);
      const head = pack([2, m.width], [2, m.height], [1, m.fps], [1, codec.length]);
      return Uint8Array.from([...head, ...codec, ...m.annexb]);
    }
    case 'stats':
      return Uint8Array.from(
        pack([2, m.fps_x10], [4, m.bitrate_kbps], [4, m.dropped], [1, m.encoder], [1, m.viewers]),
      );
    case 'server_hello':
      return Uint8Array.from(
        pack(
          [2, m.proto],
          [2, m.result],
          [1, m.lease],
          [1, m.preset],
          [1, m.encoder],
          [2, m.width],
          [2, m.height],
        ),
      );
    case 'status':
      return Uint8Array.from(pack([2, m.code], [4, m.arg]));
    case 'pong':
      return Uint8Array.from(pack([8, m.client_time]));
    case 'action_result':
      return Uint8Array.from(pack([2, m.req_id], [2, m.result]));
  }
}
