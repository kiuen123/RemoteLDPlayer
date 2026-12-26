import { toPicture, wheelNotches } from './geometry';

const box = (left: number, top: number, width: number, height: number) => ({
  left,
  top,
  width,
  height,
});

describe('toPicture', () => {
  it('maps corners and centre when the picture fills the box', () => {
    const b = box(100, 50, 1280, 720);
    const pic = { width: 1280, height: 720 };
    expect(toPicture(100, 50, b, pic)).toEqual({ x: 0, y: 0, inside: true });
    expect(toPicture(740, 410, b, pic)).toEqual({ x: 0.5, y: 0.5, inside: true });
    expect(toPicture(1380, 770, b, pic)).toEqual({ x: 1, y: 1, inside: true });
  });

  it('leaves out bars above and below', () => {
    const b = box(0, 0, 1600, 1000); // the 16:9 picture is 1600x900, 50 px bars
    const pic = { width: 1280, height: 720 };
    expect(toPicture(800, 50, b, pic)).toEqual({ x: 0.5, y: 0, inside: true });
    expect(toPicture(800, 20, b, pic)).toEqual({ x: 0.5, y: 0, inside: false });
    expect(toPicture(1600, 950, b, pic)).toEqual({ x: 1, y: 1, inside: true });
  });

  it('leaves out bars at the sides of a portrait picture', () => {
    const b = box(0, 0, 1000, 800); // the picture is 450x800, 275 px bars
    const pic = { width: 720, height: 1280 };
    expect(toPicture(275, 400, b, pic)).toEqual({ x: 0, y: 0.5, inside: true });
    expect(toPicture(500, 400, b, pic)).toEqual({ x: 0.5, y: 0.5, inside: true });
    expect(toPicture(900, 900, b, pic)).toEqual({ x: 1, y: 1, inside: false });
  });

  it('answers nothing before the size is known', () => {
    expect(toPicture(1, 1, box(0, 0, 10, 10), { width: 0, height: 0 })).toBeNull();
    expect(toPicture(1, 1, box(0, 0, 0, 0), { width: 10, height: 10 })).toBeNull();
  });
});

describe('wheelNotches', () => {
  it('turns browser wheel units into 120 per notch', () => {
    expect(wheelNotches(100, 0)).toBe(120);
    expect(wheelNotches(3, 1)).toBe(120);
    expect(wheelNotches(1, 2)).toBe(120);
  });
});
