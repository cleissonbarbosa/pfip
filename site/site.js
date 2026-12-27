"use strict";

const reduced = matchMedia("(prefers-reduced-motion: reduce)");
const one = (selector) => document.querySelector(selector);
const all = (selector) => [...document.querySelectorAll(selector)];
const ease = (v) => v * v * (3 - 2 * v);

function onEntry(elements, callback, threshold = 0.12) {
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (!entry.isIntersecting || entry.intersectionRatio < threshold) continue;
      observer.unobserve(entry.target);
      callback(entry.target);
    }
  }, { threshold });
  elements.forEach(element => observer.observe(element));
}

function navigation() {
  const menu = one(".menu");
  const links = one("#links");
  const compact = matchMedia("(max-width: 51rem)");
  const expanded = () => menu.getAttribute("aria-expanded") === "true";
  const close = () => menu.setAttribute("aria-expanded", "false");
  const layout = () => {
    menu.hidden = !compact.matches;
    close();
  };
  layout();
  compact.addEventListener("change", layout);
  menu.onclick = () => menu.setAttribute("aria-expanded", !expanded());
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && expanded()) {
      close();
      menu.focus();
    }
  });
  document.addEventListener("click", event => {
    if (!menu.contains(event.target)) close();
  });
  document.addEventListener("focusin", event => {
    if (!links.contains(event.target) && !menu.contains(event.target)) close();
  });
  const observer = new IntersectionObserver(([hero]) => {
    const home = hero.intersectionRatio >= .35;
    links.classList.toggle("scrolled", !home);
    links.children[home ? 0 : 1].setAttribute("aria-current", "location");
    links.children[home ? 1 : 0].removeAttribute("aria-current");
  }, { threshold: .35 });
  observer.observe(one(".hero"));
}

function composition() {
  const figure = one(".orbit");
  const button = one(".explore");
  const canvas = one(".orbit canvas");
  let render, animation;
  let rise = 1;
  let split = 0;
  let target = 0;
  let visible = false;
  let initial = true;

  function paint() {
    figure.classList.toggle("live", Boolean(render?.(rise, split)));
    figure.classList.toggle("open", split > .94);
  }

  function resize() {
    if (!render || !visible) return;
    const width = Math.min(1404, Math.round(canvas.clientWidth * Math.max(1.5, devicePixelRatio)));
    if (width === canvas.width) return;
    canvas.width = width;
    canvas.height = Math.round(width * 700 / 780);
    if (!initial) paint();
  }

  function move(open) {
    cancelAnimationFrame(animation);
    target = Number(open);
    button.setAttribute("aria-expanded", open);
    button.querySelector("span").textContent = open ? "Reunir as partes" : "Explorar a composição";
    const from = split;
    const tilt = rise;
    const start = performance.now();
    function tick(now) {
      const progress = reduced.matches || !visible || !render ? 1 : Math.min(1, (now - start) / 1250);
      split = from + (target - from) * ease(progress);
      rise = tilt + (1 - tilt) * ease(progress);
      paint();
      if (progress < 1) animation = requestAnimationFrame(tick);
    }
    if (visible && render && !reduced.matches) animation = requestAnimationFrame(tick);
    else tick(start);
  }

  button.hidden = false;
  button.onclick = () => {
    initial = false;
    move(!target);
  };
  canvas.addEventListener("webglcontextlost", () => {
    render = null;
    move(Boolean(target));
  });
  function sync() {
    if (!visible || reduced.matches) {
      if (render) move(Boolean(target));
      return;
    }
    if (render === undefined) {
      render = typeof createOrbit === "function" ? createOrbit(canvas) : null;
    }
    if (!render) return;
    resize();
    if (!initial) return;
    initial = false;
    const start = performance.now();
    function enter(now) {
      rise = ease(Math.min(1, Math.max(0, (now - start) / 1650)));
      paint();
      if (rise < 1) animation = requestAnimationFrame(enter);
      else move(true);
    }
    enter(start);
  }
  reduced.addEventListener("change", sync);
  new ResizeObserver(resize).observe(figure);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    sync();
  }).observe(figure);
}

function tour() {
  const buttons = all(".views button");
  const image = one(".panel img");
  const caption = one(".panel figcaption");
  // Left, top, width and height in the 1440 × 960 demonstration image.
  const shots = [
    [0, 0, 1440, 960, caption.textContent],
    [256, 153, 473, 349, "Veja a diferença entre o patrimônio total e a parte que segue sua política de alocação."],
    [753, 153, 640, 483, "Acompanhe o patrimônio ao longo do tempo. Os avisos mostram quando faltam registros."],
    [643, 660, 363, 269, "Confira os proventos líquidos dos últimos 12 meses e a média mensal."],
  ];
  one(".views").hidden = false;
  buttons.forEach((button, i) => {
    button.onclick = () => {
      buttons.forEach(item => item.setAttribute("aria-pressed", item === button));
      const [x, y, w, h, text] = shots[i];
      const scale = i === 0 ? 1 : .94 * Math.min(1440 / w, 960 / h);
      const dx = 50 - ((x + w / 2) / 1440) * scale * 100;
      const dy = 50 - ((y + h / 2) / 960) * scale * 100;
      const edges = [y / 960, 1 - (x + w) / 1440, 1 - (y + h) / 960, x / 1440];
      image.style.clipPath = `inset(${edges.map(edge => edge * 100 + "%").join(" ")} round 1%)`;
      image.style.transform = `translate(${dx}%, ${dy}%) scale(${scale})`;
      caption.textContent = text;
    };
  });
}

function traces() {
  const svg = one(".traces");
  for (let i = -16; i <= 16; i++) {
    const line = document.createElementNS(svg.namespaceURI, "ellipse");
    line.setAttribute("cx", 720);
    line.setAttribute("cy", 390);
    line.setAttribute("rx", 785);
    line.setAttribute("ry", 286);
    line.setAttribute("opacity", .53 - Math.abs(i) * .024);
    line.style.setProperty("--angle", i * 2.1 + "deg");
    svg.append(line);
  }
}

// Two banks of fine lines fold away from the answer as the question is sent.
function waveRenderer() {
  const canvas = one(".waves");
  const ctx = canvas.getContext("2d");
  if (!ctx) return () => {};
  const hill = x => Math.exp(-x * x);
  const { sin, cos, PI } = Math;
  let phase = 0;
  let spread = 0;
  let animation;
  let close;

  function paint() {
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.save();
    ctx.scale(canvas.width / 1440, canvas.height / 540);
    ctx.globalCompositeOperation = "lighter";
    const ink = ctx.createLinearGradient(0, 0, 1440, 0);
    const falloff = close ? .08 : .28;
    const opacity = .46 * (1 - spread);
    ink.addColorStop(0, "#93ecff");
    ink.addColorStop(falloff, `rgba(92,193,255,${opacity})`);
    ink.addColorStop(.5, `rgba(107,173,255,${opacity * .66})`);
    ink.addColorStop(1 - falloff, `rgba(132,221,255,${opacity})`);
    ink.addColorStop(1, "#9cdcff");
    ctx.strokeStyle = ink;
    ctx.lineWidth = close ? 1.65 : .95;
    for (let layer = 0; layer < 3; layer++) {
      ctx.globalAlpha = [.71, .52, .33][layer];
      const count = close ? 26 : 52;
      for (let i = 0; i < count; i++) {
        const k = i / count * 2 - 1;
        ctx.beginPath();
        for (let x = 0; x <= 1440; x += 8) {
          const f = x / 1440;
          const edge = Math.abs(2 * f - 1);
          const u = x + 34 * sin(phase + k + f * 5);
          const left = hill((u - 110 + 55 * spread - 120 * k) / 240);
          const right = hill((u - 1317 - 55 * spread + 138 * k) / 240);
          let y;
          if (layer === 0) {
            y = 380 - 228 * (left + right) + 126 * k * cos(6 * f + .25 * phase)
              + 69 * sin(4 * f + 1.5 * k + .72 * phase);
          } else if (layer === 1) {
            y = 352 - 120 * (left + right) + 101 * k * cos(8 * f + .45 * phase)
              + 92 * cos(f * 8.4 + k + .85 * phase);
          } else {
            y = 272 + 125 * sin(f * 6 + k + .42 * phase) + 95 * k * cos(f * 7 + .23 * phase);
          }
          const impulse = sin(spread * PI) * hill((edge - spread) / .3);
          y += 66 * spread * (1 - edge) - 106 * impulse;
          ctx.lineTo(x, y);
        }
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  new ResizeObserver(() => {
    close = canvas.clientWidth < 820;
    const scale = Math.min(1.75, devicePixelRatio, 2000 / canvas.clientWidth);
    canvas.width = canvas.clientWidth * scale;
    canvas.height = canvas.clientHeight * scale;
    paint();
  }).observe(canvas);

  return function animate(nextPhase, nextSpread, duration) {
    cancelAnimationFrame(animation);
    const start = performance.now();
    const fromPhase = phase;
    const fromSpread = spread;
    function tick(now) {
      const progress = reduced.matches ? 1 : ease(Math.min(1, (now - start) / duration));
      phase = fromPhase + (nextPhase - fromPhase) * progress;
      spread = fromSpread + (nextSpread - fromSpread) * progress;
      paint();
      if (progress < 1) animation = requestAnimationFrame(tick);
    }
    tick(start);
  };
}

function conversation() {
  const waves = waveRenderer();
  const buttons = all(".topics button");
  const answers = all(".examples article");
  const prompt = one(".prompt");
  const typed = prompt.querySelector("span");
  let selected = 0;
  let animation;
  let started = false;
  one(".topics").hidden = false;

  function showAnswer() {
    cancelAnimationFrame(animation);
    if (document.activeElement === prompt) buttons[selected].focus({ preventScroll: true });
    prompt.hidden = true;
    answers[selected].hidden = false;
    waves(4.6 + selected, 1, 1200);
  }

  function ask(index) {
    started = true;
    cancelAnimationFrame(animation);
    selected = index;
    buttons.forEach((button, i) => button.setAttribute("aria-pressed", index === i));
    answers.forEach(answer => answer.hidden = true);
    if (reduced.matches) return showAnswer();
    const question = answers[index].querySelector("h3").textContent;
    const start = performance.now();
    let length = 0;
    prompt.hidden = false;
    waves(1.25 + index, 0, 1450);
    function type(now) {
      const elapsed = now - start;
      const next = Math.min(question.length, 1 + Math.floor(elapsed / 28));
      if (next !== length) {
        length = next;
        typed.textContent = question.slice(0, length);
      }
      if (elapsed >= question.length * 28 + 720) showAnswer();
      else animation = requestAnimationFrame(type);
    }
    type(start);
  }

  answers.forEach((answer, i) => answer.hidden = i > 0 || !reduced.matches);
  buttons.forEach((button, index) => button.onclick = () => ask(index));
  prompt.onclick = showAnswer;
  reduced.addEventListener("change", showAnswer);
  onEntry([one(".demo")], () => {
    if (!started) ask(0);
  }, .24);
}

navigation();
composition();
conversation();
tour();
traces();
onEntry(all("[data-enter], .principles, .start"), element => element.classList.add("arrived"));
