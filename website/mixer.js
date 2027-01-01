const root = document.querySelector(".mixer"), tracks = [...root.querySelectorAll(".track")];
const N = 120;
// Each app gets its own recognisable rhythm.
const shapes = [
  (x) => 0.25 + 0.75 * Math.abs(Math.sin(x * 0.21) * Math.sin(x * 1.3)),
  (x) => (Math.sin(x * 0.16 + 2) > 0.1 ? 0.2 + 0.7 * Math.abs(Math.sin(x * 0.9)) : 0),
  (x) => 0.35 + 0.35 * Math.abs(Math.sin(x * 0.52)),
  (x) => (Math.sin(x * 0.1 - 1) > 0.45 ? 0.3 + 0.7 * Math.abs(Math.cos(x * 1.1)) : 0),
];
const draw = (path, height, at) => {
  let d = "";
  for (let i = 0; i < N; i++) { const h = Math.max(0.5, at(i) * height * 0.46); d += `M${i * 5 + 2.5} ${height / 2 - h}V${height / 2 + h}`; }
  path.setAttribute("d", d);
};
let level = tracks.map((t) => +(t.getAttribute("aria-pressed") === "true")), frame;
const mix = () => draw(root.querySelector(".result path"), 120, (i) => Math.min(1, Math.hypot(...level.map((l, n) => l * shapes[n](i))) / 1.5));
function update() {
  const on = tracks.map((t) => t.getAttribute("aria-pressed") === "true");
  tracks.forEach((t, i) => (t.querySelector(".state").textContent = on[i] ? root.dataset.on : root.dataset.off));
  const names = tracks.filter((_, i) => on[i]).map((t) => t.querySelector(".name").textContent);
  root.querySelector(".heard").textContent = names.length ? `${root.dataset.heard} ${names.join(", ")}` : root.dataset.none;
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  cancelAnimationFrame(frame);
  const step = () => {
    let moving = false;
    level = level.map((l, i) => { const d = +on[i] - l; if (still || Math.abs(d) < 0.01) return +on[i]; moving = true; return l + d * 0.2; });
    mix();
    if (moving) frame = requestAnimationFrame(step);
  };
  step();
}
tracks.forEach((t, i) => { draw(t.querySelector("path"), 40, shapes[i]); t.onclick = () => { t.setAttribute("aria-pressed", t.getAttribute("aria-pressed") !== "true"); update(); }; });
update();
