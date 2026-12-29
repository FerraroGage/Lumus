/** Finds out where speech starts and ends. Knows nothing about microphones, so it can be tested. */
export const RATE = 16000;
export const PIECE = 512;
const MS = (PIECE / RATE) * 1000;
const BEFORE = Math.round(320 / MS);
const QUIET = Math.round(650 / MS);
const LONGEST = Math.round(20_000 / MS);
const SHORTEST = Math.round(190 / MS);

export type Found = { type: "start" } | { type: "sure" } | { type: "end"; sound: Float32Array; over: boolean } | { type: "nothing" } | null;

export class Finder {
  private floor = 0.004;
  private before: Float32Array[] = [];
  private now: Float32Array[] | null = null;
  private loud = 0;
  private quiet = 0;
  private row = 0;
  private over = false;
  level = 0;
  /** What a voice has to reach at the least. Lower for a microphone that is set very low. */
  least = 0.005;

  /** `speaking`: Lumus is talking right now, so its own voice must not count easily. */
  add(piece: Float32Array, speaking: boolean): Found {
    let sum = 0;
    for (const s of piece) sum += s * s;
    this.level = Math.sqrt(sum / piece.length);
    // Many microphones are set low, so a quiet voice in a quiet room counts too.
    const need = speaking ? Math.max(0.011, this.floor * 3.2) * 2 : Math.max(this.least, this.floor * 3.2);
    const loud = this.level > (this.now ? need * 0.6 : need);
    if (!this.now) {
      // Follows a fan or a street slowly up, and silence quickly down.
      this.floor += (this.level - this.floor) * (this.level > this.floor ? 0.01 : 0.1);
      this.before.push(piece);
      if (this.before.length > BEFORE) this.before.shift();
      this.row = loud ? this.row + 1 : 0;
      if (this.row < 3) return null;
      this.now = [...this.before];
      this.before = [];
      this.loud = this.row;
      this.quiet = 0;
      this.over = speaking;
      return { type: "start" };
    }
    this.now.push(piece);
    if (loud) {
      this.loud++;
      this.quiet = 0;
      if (this.loud === SHORTEST + 2) return { type: "sure" };
    } else this.quiet++;
    if (this.quiet < QUIET && this.now.length < LONGEST) return null;
    const all = this.now;
    const enough = this.loud >= SHORTEST;
    this.now = null;
    this.row = 0;
    // A noise that never ends is no speech but the new silence.
    if (this.quiet < QUIET) this.floor = Math.max(this.floor, this.level * 0.5);
    if (!enough) return { type: "nothing" };
    const sound = new Float32Array(all.length * PIECE);
    all.forEach((p, i) => sound.set(p, i * PIECE));
    return { type: "end", sound, over: this.over };
  }

  get hearing() {
    return this.now !== null;
  }
}
