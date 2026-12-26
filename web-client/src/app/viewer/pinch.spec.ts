import type { Uplink } from '../core/protocol/codec';
import { InputState } from './input-state';
import { Pinch } from './pinch';

describe('Pinch', () => {
  let sent: Uplink[];
  let input: InputState;
  let pinch: Pinch;
  const touches = (act: number) =>
    sent.flatMap((m) => (m.type === 'touch' && m.act === act ? [[m.pointer_id, m.x]] : []));
  /** Where the right finger was after each move. */
  const path = () => touches(1).flatMap(([id, x]) => (id === 1 ? [x] : []));

  beforeEach(() => {
    vi.useFakeTimers();
    sent = [];
    const nextFrame = (callback: () => void) => void setTimeout(callback, 16);
    input = new InputState((m) => sent.push(m), nextFrame);
    pinch = new Pinch(input, nextFrame);
  });
  afterEach(() => vi.useRealTimers());

  it('glides two fingers apart, rests, and lifts them', () => {
    pinch.zoom(0.5, 0.5, 120);
    expect(touches(0)).toEqual([
      [0, 0.35],
      [1, 0.65],
    ]);
    vi.advanceTimersByTime(300);
    const steps = path().map((x, i, all) => x - (all[i - 1] ?? 0.65));
    expect(steps.length).toBeGreaterThan(5);
    expect(Math.max(...steps)).toBeLessThan(0.007);
    expect(path().at(-1)).toBeCloseTo(0.5 + 0.15 * 1.15);
    vi.advanceTimersByTime(300);
    expect(touches(2)).toHaveLength(2);
  });

  it('starts wide to zoom out and stays inside the picture near an edge', () => {
    pinch.zoom(0, 0.5, -120);
    expect(touches(0)).toEqual([
      [0, 0],
      [1, 0.8],
    ]);
  });

  it('takes hold again when the fingers cannot go further', () => {
    for (let i = 0; i < 9; i++) pinch.zoom(0.5, 0.5, 120);
    vi.advanceTimersByTime(500);
    pinch.zoom(0.5, 0.5, 120);
    vi.advanceTimersByTime(1000);
    expect(touches(0)).toHaveLength(4);
    expect(touches(2)).toHaveLength(4);
  });

  it('stops when everything is released', () => {
    pinch.zoom(0.5, 0.5, 120);
    vi.advanceTimersByTime(50);
    input.releaseAll();
    const before = sent.length;
    vi.advanceTimersByTime(1000);
    expect(sent).toHaveLength(before);
    expect(touches(3)).toHaveLength(2);
  });
});
