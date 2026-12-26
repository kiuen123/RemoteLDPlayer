export interface Size {
  width: number;
  height: number;
}

export interface PicturePoint {
  x: number;
  y: number;
  /** False when the point is on a black bar; x and y are then clamped to the edge. */
  inside: boolean;
}

/** Maps a client coordinate to 0..1 on a picture shown with `object-fit: contain` in `box`. */
export function toPicture(
  clientX: number,
  clientY: number,
  box: Size & { left: number; top: number },
  picture: Size,
): PicturePoint | null {
  const scale = Math.min(box.width / picture.width, box.height / picture.height);
  if (!Number.isFinite(scale) || scale <= 0) return null;
  const width = picture.width * scale;
  const height = picture.height * scale;
  const x = (clientX - box.left - (box.width - width) / 2) / width;
  const y = (clientY - box.top - (box.height - height) / 2) / height;
  const cx = Math.min(1, Math.max(0, x));
  const cy = Math.min(1, Math.max(0, y));
  return { x: cx, y: cy, inside: x === cx && y === cy };
}

/** One wheel notch is 100 px, 3 lines or 1 page in browsers, and 120 on the wire. */
const PER_UNIT = [1.2, 40, 120];

export function wheelNotches(delta: number, deltaMode: number): number {
  return Math.round(delta * (PER_UNIT[deltaMode] ?? 1.2));
}
