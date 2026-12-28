/** A plain WAV file, base64 encoded for the trip to the core. */
export function wav(sound: Float32Array, rate = 16000): string {
  const b = new DataView(new ArrayBuffer(44 + sound.length * 2));
  const word = (at: number, t: string) => [...t].forEach((c, i) => b.setUint8(at + i, c.charCodeAt(0)));
  word(0, "RIFF");
  b.setUint32(4, 36 + sound.length * 2, true);
  word(8, "WAVEfmt ");
  b.setUint32(16, 16, true);
  b.setUint16(20, 1, true);
  b.setUint16(22, 1, true);
  b.setUint32(24, rate, true);
  b.setUint32(28, rate * 2, true);
  b.setUint16(32, 2, true);
  b.setUint16(34, 16, true);
  word(36, "data");
  b.setUint32(40, sound.length * 2, true);
  sound.forEach((s, i) => b.setInt16(44 + i * 2, Math.max(-1, Math.min(1, s)) * 32767, true));
  const all = new Uint8Array(b.buffer);
  let text = "";
  for (let i = 0; i < all.length; i += 0x8000) text += String.fromCharCode(...all.subarray(i, i + 0x8000));
  return btoa(text);
}
