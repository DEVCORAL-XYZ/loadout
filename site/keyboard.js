// A key is "code label width gap", with 1 and 0 left out.
const letters = (text) => [...text].map((c) => `Key${c} ${c}`);
const ROWS = [
  ["Escape Esc", "F1 F1 1 1", "F2 F2", "F3 F3", "F4 F4", "F5 F5 1 .5", "F6 F6", "F7 F7", "F8 F8", "F9 F9 1 .5", "F10 F10", "F11 F11", "F12 F12", "PrintScreen Prt 1 .25", "ScrollLock Scr", "Pause Pau"],
  ["Backquote `", ..."1234567890".split("").map((n) => `Digit${n} ${n}`), "Minus -", "Equal =", "Backspace Back 2", "Insert Ins 1 .25", "Home Home", "PageUp PgUp"],
  ["Tab Tab 1.5", ...letters("QWERTYUIOP"), "BracketLeft [", "BracketRight ]", "Backslash \\ 1.5", "Delete Del 1 .25", "End End", "PageDown PgDn"],
  ["CapsLock Caps 1.75", ...letters("ASDFGHJKL"), "Semicolon ;", "Quote '", "Enter Enter 2.25"],
  ["ShiftLeft Shift 2.25", ...letters("ZXCVBNM"), "Comma ,", "Period .", "Slash /", "ShiftRight Shift 2.75", "ArrowUp ↑ 1 1.25"],
  ["ControlLeft Ctrl 1.25", "MetaLeft Super 1.25", "AltLeft Alt 1.25", "Space  6.25", "AltRight Alt 1.25", "Fn Fn 1.25", "ContextMenu Menu 1.25", "ControlRight Ctrl 1.25", "ArrowLeft ← 1 .25", "ArrowDown ↓", "ArrowRight →"],
];
const STATUS = {
  desktop: "No game running. Solid violet, 1600 DPI.",
  minecraft: "Playing Minecraft. Solid green, 1200 DPI.",
  xonotic: "Playing Xonotic. Solid red, 850 DPI, footsteps turned up.",
  kart: "Playing SuperTuxKart. Rainbow wave, 2400 DPI.",
};

const board = document.getElementById("board");
const keys = new Map();
ROWS.forEach((row, y) => {
  const line = board.appendChild(document.createElement("div"));
  line.className = "row";
  let x = 0;
  for (const text of row) {
    const [code, label, width = 1, gap = 0] = text.split(" ");
    const key = line.appendChild(document.createElement("div"));
    key.className = "key";
    key.appendChild(document.createElement("b")).textContent = label;
    x += Number(gap);
    const place = { x: x + width / 2, y };
    x += Number(width);
    key.style.cssText = `--w:${width};--gap:${gap};--x:${place.x.toFixed(1)}`;
    keys.set(code, { key, ...place });
  }
});

// The wave: each key takes its colour from how far along the board it is.
const still = matchMedia("(prefers-reduced-motion: reduce)");
let wave;
let offset = 0;
function paintWave() {
  offset += 6;
  for (const { key, x } of keys.values()) {
    key.style.setProperty("--c", `hsl(${(((x * 20 - offset) % 360) + 360) % 360} 95% 66%)`);
  }
}

function pick(game) {
  document.body.dataset.game = game;
  document.getElementById("status").textContent = STATUS[game];
  for (const button of document.querySelectorAll("[data-pick]")) {
    button.setAttribute("aria-pressed", button.dataset.pick === game);
  }
  const field = getComputedStyle(document.body).getPropertyValue("--field").trim();
  document.querySelector("[name=theme-color]").content = field;
  clearInterval(wave);
  if (game === "kart") {
    paintWave();
    if (!still.matches) wave = setInterval(() => document.hidden || paintWave(), 90);
  } else {
    for (const { key } of keys.values()) key.style.removeProperty("--c");
  }
}
for (const button of document.querySelectorAll("[data-pick]")) {
  button.addEventListener("click", () => pick(button.dataset.pick));
}

const press = (code) => keys.get(code)?.key.classList.add("hit");
const letGo = () => keys.forEach(({ key }) => key.classList.remove("hit"));
addEventListener("keydown", (e) => press(e.code));
addEventListener("keyup", (e) => keys.get(e.code)?.key.classList.remove("hit"));
addEventListener("blur", letGo);
addEventListener("pointerup", letGo);
addEventListener("pointercancel", letGo);
board.addEventListener("pointerdown", (e) => e.target.closest(".key")?.classList.add("hit"));
