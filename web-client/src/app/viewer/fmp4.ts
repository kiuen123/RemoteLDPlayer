/** Wraps an H.264 stream without B-frames as fragmented MP4, one fragment per picture. */

/** Units per second of every time below, the same as `pts_us`. */
export const TIMESCALE = 1_000_000;

const SPS = 7;
const PPS = 8;
const AUD = 9;

const u16 = (n: number) => [(n >>> 8) & 255, n & 255];
const u32 = (n: number) => [...u16(n >>> 16), ...u16(n & 65535)];
const ascii = (s: string) => [...s].map((c) => c.charCodeAt(0));
const zeros = (n: number) => new Array<number>(n).fill(0);

type Part = Uint8Array | number[];

function join(parts: Part[]): Uint8Array<ArrayBuffer> {
  const all = new Uint8Array(parts.reduce((sum, p) => sum + p.length, 0));
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  return all;
}

function box(type: string, ...parts: Part[]): Uint8Array<ArrayBuffer> {
  const size = 8 + parts.reduce((sum, p) => sum + p.length, 0);
  return join([u32(size), ascii(type), ...parts]);
}

/** The NAL units of an Annex-B access unit, without their start codes. */
export function splitNals(annexb: Uint8Array): Uint8Array[] {
  const nals: Uint8Array[] = [];
  let start = -1;
  const end = (at: number) => {
    if (start < 0) return;
    while (at > start && annexb[at - 1] === 0) at--; // the zero of a four byte start code
    if (at > start) nals.push(annexb.subarray(start, at));
  };
  for (let i = 0; i + 2 < annexb.length; i++) {
    if (annexb[i] === 0 && annexb[i + 1] === 0 && annexb[i + 2] === 1) {
      end(i);
      start = i + 3;
      i += 2;
    }
  }
  end(annexb.length);
  return nals;
}

const typeOf = (nal: Uint8Array) => nal[0] & 31;

/** The header of the stream, from an IDR that starts with SPS and PPS. Null without them. */
export function initSegment(
  idr: Uint8Array,
  width: number,
  height: number,
): { codec: string; data: Uint8Array<ArrayBuffer> } | null {
  const nals = splitNals(idr);
  const sps = nals.find((n) => typeOf(n) === SPS);
  const pps = nals.find((n) => typeOf(n) === PPS);
  if (!sps || sps.length < 4 || !pps) return null;
  const codec =
    'avc1.' + [...sps.subarray(1, 4)].map((b) => b.toString(16).padStart(2, '0')).join('');

  const matrix = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000].flatMap((n) => u32(n));
  const avcC = box(
    'avcC',
    [1, sps[1], sps[2], sps[3], 0xff, 0xe1],
    u16(sps.length),
    sps,
    [1],
    u16(pps.length),
    pps,
  );
  // BT.709, limited range: the stream does not say so itself.
  const colr = box('colr', ascii('nclx'), u16(1), u16(1), u16(1), [0]);
  const avc1 = box(
    'avc1',
    [...zeros(6), ...u16(1), ...zeros(16), ...u16(width), ...u16(height)],
    [...u32(0x480000), ...u32(0x480000), ...u32(0), ...u16(1), ...zeros(32), ...u16(24), 255, 255],
    avcC,
    colr,
  );
  const stbl = box(
    'stbl',
    box('stsd', u32(0), u32(1), avc1),
    box('stts', zeros(8)),
    box('stsc', zeros(8)),
    box('stsz', zeros(12)),
    box('stco', zeros(8)),
  );
  const minf = box(
    'minf',
    box('vmhd', u32(1), zeros(8)),
    box('dinf', box('dref', u32(0), u32(1), box('url ', u32(1)))),
    stbl,
  );
  const mdia = box(
    'mdia',
    box('mdhd', zeros(12), u32(TIMESCALE), u32(0), u16(0x55c4), u16(0)),
    box('hdlr', zeros(8), ascii('vide'), zeros(13)),
    minf,
  );
  const tkhd = box('tkhd', u32(3), [...zeros(8), ...u32(1), ...zeros(24)], matrix, [
    ...u16(width),
    0,
    0,
    ...u16(height),
    0,
    0,
  ]);
  // Without a duration the browser takes the stream for a live one and keeps its own delay short.
  const mvhd = box(
    'mvhd',
    [...zeros(12), ...u32(TIMESCALE), ...u32(0), ...u32(0x10000), ...u16(0x100), ...zeros(10)],
    matrix,
    [...zeros(24), ...u32(2)],
  );
  const trex = box('trex', u32(0), u32(1), u32(1), zeros(12));
  return {
    codec,
    data: join([
      box('ftyp', ascii('isom'), u32(512), ascii('isomiso5avc1mp41')),
      box('moov', mvhd, box('trak', tkhd, mdia), box('mvex', trex)),
    ]),
  };
}

/** One picture. `time` and `duration` are in units of TIMESCALE. */
export function mediaSegment(
  sequence: number,
  key: boolean,
  time: number,
  duration: number,
  annexb: Uint8Array,
): Uint8Array<ArrayBuffer> {
  const nals = splitNals(annexb).filter((n) => ![SPS, PPS, AUD].includes(typeOf(n)));
  const sample = nals.flatMap((n): Part[] => [u32(n.length), n]);
  const size = sample.reduce((sum, p) => sum + p.length, 0);
  const moof = (offset: number) =>
    box(
      'moof',
      box('mfhd', u32(0), u32(sequence)),
      box(
        'traf',
        box('tfhd', u32(0x020000), u32(1)), // offsets count from this moof
        box('tfdt', u32(0x01000000), u32(Math.floor(time / 2 ** 32)), u32(time % 2 ** 32)),
        // With data offset, duration, size and flags.
        box(
          'trun',
          u32(0x000701),
          u32(1),
          u32(offset),
          u32(duration),
          u32(size),
          u32(key ? 0x02000000 : 0x01010000),
        ),
      ),
    );
  return join([moof(moof(0).length + 8), box('mdat', ...sample)]);
}
