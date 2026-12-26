import type { Downlink, VideoMessage } from '../core/protocol/codec';

export type ToWorker =
  | { type: 'canvas'; canvas: OffscreenCanvas; decoder: 'cpu' | 'gpu' }
  /** Instead of a canvas: send `fragment` for a <video>. */
  | { type: 'fragments' }
  /** The <video> gave up on the stream. */
  | { type: 'broken' }
  | { type: 'connect'; url: string; hello: ArrayBuffer }
  | { type: 'send'; data: ArrayBuffer }
  | { type: 'close' };

export type FromWorker =
  | { type: 'message'; message: Exclude<Downlink, VideoMessage | { type: 'pong' }> }
  /** The first picture after a connect is on the canvas. */
  | { type: 'picture' }
  /** MP4 with the picture shown at `time` seconds. A new stream brings its codec. */
  | { type: 'fragment'; data: Uint8Array<ArrayBuffer>; time: number; key?: boolean; codec?: string }
  | { type: 'rtt'; ms: number }
  | { type: 'fps'; fps: number }
  | { type: 'closed' }
  /** This browser cannot decode the stream. The socket is closed. */
  | { type: 'undecodable' };
