// Hands on the sound of the microphone in pieces of 32 ms.
class Ear extends AudioWorkletProcessor {
  constructor() {
    super();
    this.all = new Float32Array(512);
    this.n = 0;
  }
  process([input]) {
    const c = input[0];
    if (!c) return true;
    for (let i = 0; i < c.length; i++) {
      this.all[this.n++] = c[i];
      if (this.n === this.all.length) {
        this.port.postMessage(this.all.slice());
        this.n = 0;
      }
    }
    return true;
  }
}
registerProcessor("ear", Ear);
