// Draws the tray icon and makes the sounds. Run with: node scripts/make-assets.mjs
import { writeFileSync } from "node:fs";
import { deflateSync, crc32 } from "node:zlib";

const out = new URL("../crates/kept-recorder/assets/", import.meta.url);
const PURPLE = [0x7f, 0x77, 0xdd];

// The letter K, made of a bar and a rewind triangle. Coordinates are out of 64.
const BAR = { left: 10, right: 24, top: 10, bottom: 54, corner: 3 };
const TRIANGLE = [[54, 10], [54, 54], [27, 32]];
const ROUND = 1.5;

function covered(px, py) {
  const x = px * 64, y = py * 64;
  const dx = Math.max(BAR.left + BAR.corner - x, x - BAR.right + BAR.corner, 0);
  const dy = Math.max(BAR.top + BAR.corner - y, y - BAR.bottom + BAR.corner, 0);
  if (Math.hypot(dx, dy) <= BAR.corner) return true;
  let inside = true, near = Infinity;
  TRIANGLE.forEach(([ax, ay], i) => {
    const [bx, by] = TRIANGLE[(i + 1) % 3], ex = bx - ax, ey = by - ay;
    if (ex * (y - ay) - ey * (x - ax) < 0) inside = false;
    const t = Math.min(Math.max(((x - ax) * ex + (y - ay) * ey) / (ex * ex + ey * ey), 0), 1);
    near = Math.min(near, Math.hypot(x - ax - t * ex, y - ay - t * ey));
  });
  return inside || near <= ROUND;
}

function png(size) {
  const n = 8, rows = [];
  for (let y = 0; y < size; y++) {
    const row = Buffer.alloc(1 + size * 4);
    for (let x = 0; x < size; x++) {
      let hit = 0;
      for (let i = 0; i < n * n; i++) hit += covered((x + ((i % n) + 0.5) / n) / size, (y + (Math.floor(i / n) + 0.5) / n) / size);
      row.set([...PURPLE, Math.round((hit / (n * n)) * 255)], 1 + x * 4);
    }
    rows.push(row);
  }
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]), b = Buffer.alloc(body.length + 8);
    b.writeUInt32BE(data.length, 0);
    body.copy(b, 4);
    b.writeUInt32BE(crc32(body), body.length + 4);
    return b;
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(size, 0);
  head.writeUInt32BE(size, 4);
  head.set([8, 6, 0, 0, 0], 8);
  const sign = Buffer.from([0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10]);
  return Buffer.concat([sign, chunk("IHDR", head), chunk("IDAT", deflateSync(Buffer.concat(rows), { level: 9 })), chunk("IEND", Buffer.alloc(0))]);
}

const sizes = [16, 20, 24, 32, 40, 48, 64, 256], images = sizes.map(png);
const dir = Buffer.alloc(6 + 16 * sizes.length);
dir.writeUInt16LE(1, 2);
dir.writeUInt16LE(sizes.length, 4);
let at = dir.length;
sizes.forEach((s, i) => {
  const e = 6 + 16 * i;
  dir.set([s % 256, s % 256, 0, 0, 1, 0, 32, 0], e);
  dir.writeUInt32LE(images[i].length, e + 8);
  dir.writeUInt32LE(at, e + 12);
  at += images[i].length;
});
writeFileSync(new URL("tray.ico", out), Buffer.concat([dir, ...images]));

const color = "#" + PURPLE.map((c) => c.toString(16).padStart(2, "0")).join("");
writeFileSync(new URL("logo.svg", out), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="${color}"><title>Kept</title><rect x="${BAR.left}" y="${BAR.top}" width="${BAR.right - BAR.left}" height="${BAR.bottom - BAR.top}" rx="${BAR.corner}"/><path d="M${TRIANGLE.join("L")}z" stroke="${color}" stroke-width="${ROUND * 2}" stroke-linejoin="round"/></svg>\n`);

// Soft notes: when each starts, its pitch, and how fast it fades.
const rate = 44100;
const sounds = {
  saved: [[0, 659.26, 11], [0.09, 987.77, 11]],
  // One for each kind of play, the same in every game.
  support: [[0, 783.99, 13], [0.09, 1046.5, 10]],
  score: [[0, 659.26, 14], [0.08, 830.61, 14], [0.16, 987.77, 9]],
  special: [[0, 659.26, 14], [0.08, 830.61, 14], [0.16, 987.77, 14], [0.24, 1318.51, 9], [0.36, 1661.22, 7]],
  picture: [[0, 1567.98, 38], [0.07, 1174.66, 38]],
  start: [[0, 440, 13], [0.12, 659.26, 10]],
  stop: [[0, 659.26, 13], [0.12, 440, 10]],
  ready: [[0, 523.25, 8], [0.05, 783.99, 8], [0.1, 1046.5, 7]],
};
const note = (t, hz, fade) => (t < 0 ? 0 : Math.min(t / 0.005, 1) * Math.exp(-t * fade) * (Math.sin(2 * Math.PI * hz * t) + 0.25 * Math.sin(4 * Math.PI * hz * t)));
for (const [name, notes] of Object.entries(sounds)) {
  const [last, , fade] = notes.at(-1), count = Math.round(rate * (last + 4 / fade)), wav = Buffer.alloc(44 + count * 2);
  const at = (i) => notes.reduce((sum, [start, hz, f]) => sum + note(i / rate - start, hz, f), 0);
  let loudest = 0;
  for (let i = 0; i < count; i++) loudest = Math.max(loudest, Math.abs(at(i)));
  wav.write("RIFF", 0); wav.writeUInt32LE(36 + count * 2, 4); wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(rate, 24); wav.writeUInt32LE(rate * 2, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34);
  wav.write("data", 36); wav.writeUInt32LE(count * 2, 40);
  // All equally loud.
  for (let i = 0; i < count; i++) wav.writeInt16LE(Math.round((at(i) / loudest) * Math.min((count - i) / 800, 1) * 0.22 * 32767), 44 + i * 2);
  writeFileSync(new URL(`${name}.wav`, out), wav);
}
