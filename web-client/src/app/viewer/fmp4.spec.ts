import { initSegment, mediaSegment, splitNals } from './fmp4';

const SPS = [0x67, 0x42, 0xe0, 0x1f, 0x95];
const PPS = [0x68, 0xce, 0x3c, 0x80 | 1];
const IDR = [0x65, 0x88, 0, 0, 3, 1];
const unit = new Uint8Array([0, 0, 0, 1, ...SPS, 0, 0, 0, 1, ...PPS, 0, 0, 1, ...IDR]);

/** Walks the boxes, checking that the sizes add up. */
function boxes(data: Uint8Array): { type: string; body: Uint8Array }[] {
  const found = [];
  const view = new DataView(data.buffer, data.byteOffset, data.length);
  let at = 0;
  while (at < data.length) {
    const size = view.getUint32(at);
    expect(size).toBeGreaterThanOrEqual(8);
    expect(at + size).toBeLessThanOrEqual(data.length);
    const type = String.fromCharCode(...data.subarray(at + 4, at + 8));
    found.push({ type, body: data.subarray(at + 8, at + size) });
    at += size;
  }
  return found;
}

describe('fmp4', () => {
  it('splits by three and four byte start codes', () => {
    expect(splitNals(unit).map((n) => [...n])).toEqual([SPS, PPS, IDR]);
    expect(splitNals(new Uint8Array())).toEqual([]);
  });

  it('makes the header from the parameter sets of an IDR', () => {
    const init = initSegment(unit, 1280, 720)!;
    expect(init.codec).toBe('avc1.42e01f');
    expect(boxes(init.data).map((b) => b.type)).toEqual(['ftyp', 'moov']);
    expect(boxes(boxes(init.data)[1].body).map((b) => b.type)).toEqual(['mvhd', 'trak', 'mvex']);
    expect(initSegment(new Uint8Array([0, 0, 1, ...IDR]), 1280, 720)).toBeNull();
  });

  it('puts one picture in a fragment, and the offset points at it', () => {
    const time = 5 * 2 ** 32 + 7;
    const data = mediaSegment(3, true, time, 1000, unit);
    const [moof, mdat] = boxes(data);
    expect([moof.type, mdat.type]).toEqual(['moof', 'mdat']);
    expect([...mdat.body]).toEqual([0, 0, 0, IDR.length, ...IDR]);
    const [tfhd, tfdt, trun] = boxes(boxes(moof.body)[1].body);
    expect([tfhd.type, tfdt.type, trun.type]).toEqual(['tfhd', 'tfdt', 'trun']);
    const at = (b: Uint8Array, i: number) => new DataView(b.buffer, b.byteOffset).getUint32(i);
    expect([at(tfdt.body, 4), at(tfdt.body, 8)]).toEqual([5, 7]);
    expect(at(trun.body, 8)).toBe(moof.body.length + 8 + 8);
    expect(at(trun.body, 16)).toBe(mdat.body.length);
  });
});
