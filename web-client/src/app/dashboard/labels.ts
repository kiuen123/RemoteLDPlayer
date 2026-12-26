import type { InstanceState } from '../core/api';

export const STATE_TEXT: Record<InstanceState, string> = {
  running: 'Đang chạy',
  starting: 'Đang khởi động',
  queued: 'Chờ khởi động',
  stopped: 'Đã tắt',
};

export const PROFILE_TEXT = { ld9: 'LD9', ld14: 'LD14' } as const;

/** Lower case without Vietnamese marks, so "tho xay" finds "Thợ xây". */
export function plain(text: string): string {
  return text.normalize('NFD').replace(/\p{M}/gu, '').replace(/[đĐ]/g, 'd').toLowerCase();
}

/** Whole repeat count from 0 to 9999 (0 is endless), or null when empty or invalid. */
export function parseTimes(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const n = Number(trimmed);
  return n >= 0 && n <= 9999 ? n : null;
}
