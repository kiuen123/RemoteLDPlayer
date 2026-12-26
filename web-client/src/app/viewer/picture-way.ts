/**
 * How this page can show video: with WebCodecs (https and localhost only) or, with a little more
 * delay, through a <video> element, which also works over plain http inside a VPN. Null: not at all.
 */
export function pictureWay(): 'webcodecs' | 'video' | null {
  if ('VideoDecoder' in window && 'transferControlToOffscreen' in HTMLCanvasElement.prototype) {
    return 'webcodecs';
  }
  return 'MediaSource' in window && MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01F"')
    ? 'video'
    : null;
}
