/** The glowing ring around the lamp. */
export type Mood = "listening" | "thinking" | "speaking" | "acting" | "asking";
export interface Scene { mood: Mood; level: number; open: boolean }

const AMBER = "255, 190, 92";
const WARM = "255, 226, 170";
const CLAY = "236, 132, 84";
const lamp = [new Path2D("M256 0v176"), new Path2D("M124 298a132 132 0 0 1 264 0z"), new Path2D("M104 304h304"), new Path2D("M196 334a60 60 0 0 0 120 0z"), new Path2D("M256 424v38M166 398l-26 30M346 398l26 30")];

export class Ring {
  private c: CanvasRenderingContext2D;
  private grown = 0;
  private level = 0;
  private spin = 0;
  private speed = 0.2;
  private last = 0;
  private marks: { x: number; y: number; at: number }[] = [];
  private waves = Array.from({ length: 96 }, (_, i) => Math.sin(i * 12.9898) * 0.5 + 0.5);

  constructor(private canvas: HTMLCanvasElement, private still: boolean) {
    this.c = canvas.getContext("2d")!;
  }

  mark(x: number, y: number) {
    this.marks.push({ x, y, at: performance.now() });
  }

  /** Draws one picture. False when there is nothing left to see. */
  draw(now: number, s: Scene): boolean {
    const dt = Math.min(50, now - (this.last || now)) / 1000;
    this.last = now;
    const { canvas, c } = this;
    const dots = devicePixelRatio || 1;
    const [w, h] = [innerWidth, innerHeight];
    if (canvas.width !== Math.round(w * dots) || canvas.height !== Math.round(h * dots)) {
      canvas.width = Math.round(w * dots);
      canvas.height = Math.round(h * dots);
    }
    c.setTransform(dots, 0, 0, dots, 0, 0);
    c.clearRect(0, 0, w, h);
    this.grown += ((s.open ? 1 : 0) - this.grown) * Math.min(1, dt * (s.open ? 7 : 11));
    this.level += (Math.min(1, s.level) - this.level) * Math.min(1, dt * 16);
    const fast = { listening: 0.22, thinking: 2.6, speaking: 0.5, acting: 1.3, asking: 0.1 }[s.mood];
    this.speed += (fast - this.speed) * Math.min(1, dt * 4);
    if (!this.still) this.spin += this.speed * dt;
    if (!s.open && this.grown < 0.01) return false;

    const g = this.grown;
    const [x, y] = [w / 2, h - 168];
    const r = 74 * (0.4 + 0.6 * g);
    const main = s.mood === "asking" ? CLAY : AMBER;
    c.save();
    c.globalAlpha = g;
    c.globalCompositeOperation = "lighter";
    c.translate(x, y);

    const glow = c.createRadialGradient(0, 0, r * 0.2, 0, 0, r * (2.3 + this.level));
    glow.addColorStop(0, `rgba(${main}, ${0.3 + this.level * 0.25})`);
    glow.addColorStop(0.45, `rgba(${main}, ${0.09 + this.level * 0.1})`);
    glow.addColorStop(1, `rgba(${main}, 0)`);
    c.fillStyle = glow;
    c.fillRect(-r * 4, -r * 4, r * 8, r * 8);

    const arc = (radius: number, from: number, size: number, width: number, color: string, alpha: number) => {
      c.beginPath();
      c.arc(0, 0, radius, from, from + size);
      c.lineWidth = width;
      c.strokeStyle = `rgba(${color}, ${alpha})`;
      c.stroke();
    };
    const turn = Math.PI * 2;
    // Fine marks, like on the dial of an instrument.
    for (let i = 0; i < 72; i++) {
      const a = (i / 72) * turn - this.spin * 0.35;
      const long = i % 6 === 0;
      c.beginPath();
      c.moveTo(Math.cos(a) * r * 1.42, Math.sin(a) * r * 1.42);
      c.lineTo(Math.cos(a) * r * (long ? 1.52 : 1.47), Math.sin(a) * r * (long ? 1.52 : 1.47));
      c.lineWidth = long ? 1.6 : 1;
      c.strokeStyle = `rgba(${main}, ${long ? 0.7 : 0.3})`;
      c.stroke();
    }
    for (const [n, at, size] of [[0, 0, 1.5], [1, 2.2, 0.9], [2, 3.9, 1.7]] as const) arc(r * 1.28, at + this.spin + n * 0.1, size, 2.2, main, 0.65);
    for (const [at, size] of [[0.6, 0.5], [2.7, 1.1], [4.9, 0.4]] as const) arc(r * 1.17, at - this.spin * 1.6, size, 5, main, 0.28);

    // The voice, as a line that breathes around the lamp.
    c.beginPath();
    const n = this.waves.length;
    for (let i = 0; i <= n; i++) {
      const a = (i / n) * turn;
      const t = this.still ? 0 : now / 1000;
      const wave = Math.sin(a * 5 + t * 5) * 0.5 + Math.sin(a * 9 - t * 7.3) * 0.32 + (this.waves[i % n] - 0.5) * 0.5;
      const at = r * (1 + 0.012 * Math.sin(t * 2) + wave * this.level * 0.24);
      if (i) c.lineTo(Math.cos(a) * at, Math.sin(a) * at);
      else c.moveTo(Math.cos(a) * at, Math.sin(a) * at);
    }
    c.closePath();
    c.shadowColor = `rgba(${main}, 0.9)`;
    c.shadowBlur = 16;
    c.lineWidth = 2.6;
    c.strokeStyle = `rgba(${WARM}, 0.95)`;
    c.stroke();
    if (s.mood === "thinking") {
      arc(r * 1.28, this.spin * 2.2, 0.8, 3.4, WARM, 0.95);
      arc(r * 1.28, this.spin * 2.2 + Math.PI, 0.35, 3.4, WARM, 0.8);
    }

    // The lamp in the middle, brighter while it talks.
    const size = (r * 0.98) / 480;
    c.scale(size, size);
    c.translate(-256, -250);
    c.lineCap = "round";
    c.strokeStyle = c.fillStyle = `rgba(${WARM}, 0.92)`;
    c.lineWidth = 26;
    c.stroke(lamp[0]);
    c.fill(lamp[1]);
    c.stroke(lamp[2]);
    c.strokeStyle = c.fillStyle = `rgba(${main}, ${0.65 + this.level * 0.35})`;
    c.shadowBlur = 24 + this.level * 40;
    c.fill(lamp[3]);
    c.stroke(lamp[4]);
    c.restore();

    // Closes in on the place it is about to click.
    this.marks = this.marks.filter((m) => now - m.at < 1100);
    for (const m of this.marks) {
      const t = (now - m.at) / 1100;
      const e = 1 - (1 - Math.min(1, t * 3)) ** 3;
      c.save();
      c.globalAlpha = 1 - Math.max(0, t - 0.45) / 0.55;
      c.shadowColor = `rgba(${AMBER}, 1)`;
      c.shadowBlur = 14;
      c.strokeStyle = `rgba(${WARM}, 1)`;
      c.lineWidth = 2.5;
      c.beginPath();
      c.arc(m.x, m.y, 62 - 44 * e, 0, turn);
      c.stroke();
      c.setLineDash([9, 8]);
      c.lineWidth = 1.5;
      c.beginPath();
      c.arc(m.x, m.y, 76 - 44 * e, this.spin * 3, this.spin * 3 + turn);
      c.stroke();
      c.restore();
    }
    return true;
  }
}
