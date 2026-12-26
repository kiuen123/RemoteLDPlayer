import { FrameGate, MAX_DECODE_QUEUE } from './frame-gate';

describe('FrameGate', () => {
  function live() {
    const gate = new FrameGate();
    gate.needKey();
    expect(gate.accept(true, 0, 0)).toEqual({ decode: true, reset: false, requestKeyframe: false });
    return gate;
  }

  it('decodes every frame of a healthy stream', () => {
    const gate = live();
    for (let i = 1; i < 50; i++) {
      expect(gate.accept(false, 1, i * 33).decode).toBe(true);
    }
  });

  it('drops P-frames until an IDR and asks for one, at most every 2 seconds', () => {
    const gate = new FrameGate();
    gate.needKey();
    expect(gate.accept(false, 0, 0)).toEqual({
      decode: false,
      reset: false,
      requestKeyframe: true,
    });
    expect(gate.accept(false, 0, 1999).requestKeyframe).toBe(false);
    expect(gate.accept(false, 0, 2000).requestKeyframe).toBe(true);
    expect(gate.accept(true, 0, 2100).decode).toBe(true);
    expect(gate.accept(false, 0, 2133).decode).toBe(true);
  });

  it('stops feeding the decoder when its queue is too long, and never resumes on a P-frame', () => {
    const gate = live();
    const full = MAX_DECODE_QUEUE + 1;
    expect(gate.accept(false, full, 100)).toEqual({
      decode: false,
      reset: false,
      requestKeyframe: true,
    });
    expect(gate.accept(false, 0, 133).decode).toBe(false);
    expect(gate.accept(true, 0, 166)).toEqual({
      decode: true,
      reset: false,
      requestKeyframe: false,
    });
  });

  it('throws away the backlog when an IDR arrives while the queue is still too long', () => {
    const gate = live();
    expect(gate.accept(true, MAX_DECODE_QUEUE + 1, 100)).toEqual({
      decode: true,
      reset: true,
      requestKeyframe: false,
    });
  });

  it('waits for an IDR again after a decoder error', () => {
    const gate = live();
    gate.needKey();
    expect(gate.accept(false, 0, 100).decode).toBe(false);
  });
});
