import vectors from '../../../../../protocol/test-vectors/vectors.json';
import errorCodes from '../../../../../protocol/error-codes.json';
import { decodeUplink, encodeDownlink } from '../../../../e2e/mock/wire';
import { Code, encodeUplink, decodeDownlink, splitText, type Uplink } from './codec';

const unhex = (h: string) => Uint8Array.from(h.match(/../g) ?? [], (b) => parseInt(b, 16));
const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');

/** Vector fields name video bytes `annexb_hex`; the codec returns them as `annexb`. */
function toFields(msg: object): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(msg).map(([k, v]) => (v instanceof Uint8Array ? [`${k}_hex`, hex(v)] : [k, v])),
  );
}

describe('protocol vectors', () => {
  for (const v of vectors.valid.filter((v) => v.dir === 'up')) {
    it(`encodes ${v.name}`, () => {
      expect(hex(encodeUplink(v.fields as Uplink))).toBe(v.hex);
    });
    it(`mock server reads ${v.name}`, () => {
      expect(decodeUplink(unhex(v.hex))).toEqual(v.fields);
    });
  }

  for (const v of vectors.valid.filter((v) => v.dir === 'down')) {
    it(`decodes ${v.name}`, () => {
      expect(toFields(decodeDownlink(unhex(v.hex))!)).toEqual(v.fields);
    });
    it(`mock server writes ${v.name}`, () => {
      const { annexb_hex, ...rest } = v.fields as { annexb_hex?: string };
      const msg = annexb_hex === undefined ? rest : { ...rest, annexb: unhex(annexb_hex) };
      expect(hex(encodeDownlink(msg as never))).toBe(v.hex);
    });
  }

  for (const v of vectors.invalid_uplink) {
    it(`mock server rejects ${v.name}`, () => {
      expect(() => decodeUplink(unhex(v.hex))).toThrow();
    });
  }

  it('covers both directions of the whole file', () => {
    expect(vectors.valid.every((v) => v.dir === 'up' || v.dir === 'down')).toBe(true);
  });
});

describe('codec edges', () => {
  it('uses the shared error codes', () => {
    expect(Code).toEqual(errorCodes);
  });

  it('ignores reserved and unknown downlink types', () => {
    const b = unhex('0900000000000000000000000100');
    expect(decodeDownlink(b)).toBeNull();
  });

  it('rejects a downlink message whose length field is wrong', () => {
    expect(() => decodeDownlink(unhex('0700000000000000000000000500100000'))).toThrow();
    expect(() => decodeDownlink(unhex('07'))).toThrow();
  });

  it('rejects a payload that is too long or too short for its type', () => {
    expect(() => decodeDownlink(unhex('0700000000000000000000000500100000' + '00'))).toThrow();
    expect(() => decodeDownlink(unhex('0700000000000000000000000700100000' + '000000'))).toThrow();
  });

  it('reads messages that sit inside a larger buffer', () => {
    const v = vectors.valid.find((v) => v.name === 'stats')!;
    const big = new Uint8Array(100);
    big.set(unhex(v.hex), 7);
    expect(decodeDownlink(big.subarray(7, 7 + v.hex.length / 2))).toEqual(v.fields);
  });

  it('refuses to send a coordinate that is not finite', () => {
    const touch = { type: 'touch', act: 0, pointer_id: 0, x: NaN, y: 0, pressure: 0 } as const;
    expect(() => encodeUplink(touch)).toThrow();
  });

  it('refuses empty and oversized text', () => {
    expect(() => encodeUplink({ type: 'text', text: '' })).toThrow();
    expect(() => encodeUplink({ type: 'text', text: 'a'.repeat(1025) })).toThrow();
  });

  it('splits long text into 1024-byte pieces without cutting a character', () => {
    const text = 'a' + 'ạ😀'.repeat(400);
    const parts = splitText(text);
    expect(parts.join('')).toBe(text);
    for (const p of parts) {
      expect(new TextEncoder().encode(p).length).toBeLessThanOrEqual(1024);
      expect(() => encodeURIComponent(p)).not.toThrow(); // throws on a lone surrogate
    }
    expect(splitText('')).toEqual([]);
  });
});
