export const REPLAY_OBJECT = /^(0|[1-9]\d*)(?:\.json(?:\.gz)?)?$/;

export const isGzip = (bytes: Uint8Array) => bytes.length >= 2 && bytes[0] === 0x1f && bytes[1] === 0x8b;
