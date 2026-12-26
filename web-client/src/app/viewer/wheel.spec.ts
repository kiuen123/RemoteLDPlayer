import type { Uplink } from '../core/protocol/codec';
import { InputState } from './input-state';
import { Wheel } from './wheel';

describe('Wheel', () => {
  let sent: Uplink[];
  let input: InputState;
  let wheel: Wheel;
  const touches = (act: number) =>
    sent.flatMap((m) => (m.type === 'touch' && m.act === act ? [[m.x, m.y]] : []));

  beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    const nextFrame = (callback: () => void) => void setTimeout(callback, 16);
    input = new InputState((m) => sent.push(m), nextFrame);
    wheel = new Wheel(input, nextFrame);
  });
  afterEach(() => vi.useRealTimers());

  it('drags the page down for a notch up, rests, and lifts the finger', () => {
    wheel.scroll(0.5, 0.5, 0, 120);
    expect(touches(0)).toEqual([[0.5, 0.5]]);
    vi.advanceTimersByTime(400);
    const path = touches(1).map(([, y]) => y);
    expect(path.length).toBeGreaterThan(5);
    expect([...path].sort()).toEqual(path);
    expect(path.at(-1)).toBeCloseTo(0.62);
    expect(sent.every((m) => m.type === 'touch')).toBe(true);
    vi.advanceTimersByTime(300);
    expect(touches(2)).toHaveLength(1);
  });

  it('goes left to scroll right', () => {
    wheel.scroll(0.5, 0.5, 120, 0);
    vi.advanceTimersByTime(1000);
    expect(touches(2)[0][0]).toBeCloseTo(0.38);
  });

  it('never taps: a tiny movement waits for more, and is forgotten', () => {
    wheel.scroll(0.5, 0.5, 0, 20);
    vi.advanceTimersByTime(1000);
    wheel.scroll(0.5, 0.5, 0, 40);
    expect(sent).toEqual([]);
    wheel.scroll(0.5, 0.5, 0, 40);
    expect(touches(0)).toHaveLength(1);
  });

  it('has room at an edge and takes hold again when it can go no further', () => {
    wheel.scroll(0.5, 0.99, 0, 120);
    expect(touches(0)).toEqual([[0.5, 0.6]]);
    for (let i = 0; i < 5; i++) wheel.scroll(0.5, 0.99, 0, 120);
    vi.advanceTimersByTime(300);
    expect(touches(1).at(-1)![1]).toBeCloseTo(0.92);
    expect(touches(2)).toHaveLength(0);
    wheel.scroll(0.5, 0.99, 0, 120);
    expect(touches(2)).toHaveLength(1);
    expect(touches(0)).toHaveLength(2);
  });

  it('stays out of the way of real fingers', () => {
    input.down(1, 0.5, 0.5);
    wheel.scroll(0.5, 0.5, 0, 120);
    expect(sent).toHaveLength(1);
    input.up(1, 0.5, 0.5);
    wheel.scroll(0.5, 0.5, 0, 120);
    wheel.end();
    expect(touches(2)).toHaveLength(2);
    const before = sent.length;
    vi.advanceTimersByTime(1000);
    expect(sent).toHaveLength(before);
  });
});
