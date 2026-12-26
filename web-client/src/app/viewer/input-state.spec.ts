import type { Uplink } from '../core/protocol/codec';
import { InputState } from './input-state';

describe('InputState', () => {
  let sent: Uplink[];
  let frame: (() => void) | null;
  let input: InputState;
  const tick = () => {
    const f = frame;
    frame = null;
    f?.();
  };

  beforeEach(() => {
    sent = [];
    frame = null;
    input = new InputState(
      (m) => sent.push(m),
      (cb) => (frame = cb),
    );
  });

  const touches = () =>
    sent.map((m) => (m.type === 'touch' ? [m.act, m.pointer_id, m.x, m.y] : m.type));

  it('sends one move per pointer per frame, with the newest position', () => {
    input.down(4001, 0, 0);
    input.down(4002, 1, 1);
    input.move(4001, 0.1, 0);
    input.move(4001, 0.2, 0);
    input.move(4002, 0.9, 1);
    expect(sent).toHaveLength(2);
    tick();
    expect(touches().slice(2)).toEqual([
      [1, 0, 0.2, 0],
      [1, 1, 0.9, 1],
    ]);
    tick();
    expect(sent).toHaveLength(4);
  });

  it('sends the final position with up and drops the waiting move', () => {
    input.down(1, 0, 0);
    input.move(1, 0.5, 0.5);
    input.up(1, 0.6, 0.5);
    tick();
    expect(touches()).toEqual([
      [0, 0, 0, 0],
      [2, 0, 0.6, 0.5],
    ]);
  });

  it('ignores moves and ups of pointers that are not down', () => {
    input.move(1, 0.5, 0.5);
    input.up(1, 0.5, 0.5);
    input.cancel(1);
    tick();
    expect(sent).toEqual([]);
  });

  it('gives a freed slot to the next pointer', () => {
    input.down(1, 0, 0);
    input.down(2, 0, 0);
    input.up(1, 0, 0);
    input.down(3, 0, 0);
    expect(touches().at(-1)).toEqual([0, 0, 0, 0]);
  });

  it('releases every key and pointer once', () => {
    input.down(1, 0.3, 0.4);
    input.move(1, 0.5, 0.6);
    input.key(0x11, true);
    input.key(0xe04d, true);
    sent = [];
    input.releaseAll();
    tick();
    expect(sent).toEqual([
      { type: 'touch', act: 3, pointer_id: 0, x: 0.5, y: 0.6, pressure: 0 },
      { type: 'key', act: 1, scancode: 0x11 },
      { type: 'key', act: 1, scancode: 0xe04d },
    ]);
    input.releaseAll();
    input.key(0x11, false);
    expect(sent).toHaveLength(3);
  });
});
