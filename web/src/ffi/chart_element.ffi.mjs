// Custom element `<pfip-chart>` rendering responsive, accessible pure-SVG
// line, multi-line, horizontal bar, stacked bar and waterfall charts with
// ZERO external dependencies.
//
// Reads PFIP CSS design tokens (`--color-accent`, `--color-text`, etc.) directly
// through Shadow DOM custom property inheritance so Light & Dark theme switches
// apply immediately.

const SVG_NS = "http://www.w3.org/2000/svg";

const SHADOW_STYLES = `
  :host {
    display: block;
    width: 100%;
    position: relative;
    font-family: var(--font-sans, system-ui, sans-serif);
    color: var(--color-text, #14171D);
  }

  .wrap {
    position: relative;
    width: 100%;
  }

  svg {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }

  .grid-line {
    stroke: var(--color-divider, #DCE1EA);
    stroke-width: 1;
  }

  .axis-label {
    fill: var(--color-text-muted, #454C59);
    font-family: var(--font-sans, system-ui, sans-serif);
    font-size: 12px;
    font-variant-numeric: lining-nums tabular-nums;
  }

  .line-path {
    fill: none;
    stroke: var(--color-chart-primary, var(--color-accent, #0053B3));
    stroke-width: 2.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .line-path--animate {
    animation: pfip-draw var(--duration-chart, 700ms) cubic-bezier(0.22, 1, 0.36, 1) forwards;
  }

  .point-dot {
    fill: var(--color-background, #F3F5FA);
    stroke: var(--color-chart-primary, var(--color-accent, #0053B3));
    stroke-width: 2;
    cursor: pointer;
  }

  .point-dot--latest {
    fill: var(--color-chart-primary, var(--color-accent, #0053B3));
  }

  .point-hit {
    fill: transparent;
    cursor: pointer;
    outline: none;
  }

  .point-hit:focus-visible + .point-dot {
    stroke: var(--color-focus, #005EC9);
    stroke-width: 3;
  }

  .latest-label {
    fill: var(--color-text, #14171D);
    font-family: var(--font-sans, system-ui, sans-serif);
    font-size: 12px;
    font-weight: 700;
    font-variant-numeric: lining-nums tabular-nums;
  }

  /* Track and fill are pills (ADR 0021): their rx and ry are half the bar
     height, set where the bar is drawn. */
  .bar-track {
    fill: var(--color-navigation, #E6ECF6);
  }

  .bar-fill {
    fill: var(--color-accent, #0053B3);
    transform-box: fill-box;
    transform-origin: left center;
  }

  .bar-fill--animate {
    animation: pfip-bar-grow var(--duration-chart, 700ms) cubic-bezier(0.22, 1, 0.36, 1) forwards;
  }

  .bar-row {
    outline: none;
    cursor: default;
  }

  .bar-row:focus-visible .bar-track {
    stroke: var(--color-focus, #005EC9);
    stroke-width: 2;
  }

  .bar-name {
    fill: var(--color-text, #14171D);
    font-size: 13px;
    font-weight: 700;
  }

  .bar-meta {
    fill: var(--color-text-muted, #454C59);
    font-size: 12px;
    font-variant-numeric: lining-nums tabular-nums;
  }

  .tooltip {
    position: absolute;
    pointer-events: none;
    z-index: 5;
    padding: 8px 12px;
    border-radius: var(--radius-item, 16px);
    background-color: var(--color-surface, #FFFFFF);
    color: var(--color-text, #14171D);
    border: 1px solid var(--color-divider, #DCE1EA);
    box-shadow: var(--shadow-overlay, 0 8px 24px rgb(19 44 82 / 16%));
    font-size: 12px;
    line-height: 1.4;
    white-space: nowrap;
    opacity: 0;
    transition: opacity var(--duration-fast, 150ms) var(--ease-standard, ease);
  }

  .tooltip--visible {
    opacity: 1;
  }

  .tooltip-value {
    font-weight: 700;
    font-variant-numeric: lining-nums tabular-nums;
  }

  .tooltip-sub {
    color: var(--color-text-muted, #454C59);
  }

  .discreet-empty {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 12rem;
    padding: 1.5rem;
    border-radius: var(--radius-nested, 8px);
    background-color: var(--color-surface, #FFFFFF);
    border: 1px dashed var(--color-divider, #DCE1EA);
    color: var(--color-text-muted, #454C59);
    font-size: 0.875rem;
    text-align: center;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 16px;
    margin: 0 0 8px;
    padding: 0;
    list-style: none;
    font-size: 12px;
    color: var(--color-text-muted, #454C59);
  }

  .legend-item {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .legend-line {
    display: inline-block;
    width: 22px;
    height: 10px;
  }

  .legend-box {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
  }

  .series-path {
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .series-path--primary {
    stroke: var(--color-chart-primary, var(--color-accent, #0053B3));
    stroke-width: 2.75;
  }

  .series-path--ref-1 {
    stroke: var(--color-chart-ref-1, #7043AC);
    stroke-width: 1.75;
  }

  .series-path--ref-2 {
    stroke: var(--color-chart-ref-2, #00696F);
    stroke-width: 1.75;
  }

  .series-path--ref-3 {
    stroke: var(--color-chart-ref-3, #A12C66);
    stroke-width: 1.75;
  }

  .band-area {
    fill: var(--color-chart-primary, var(--color-accent, #0053B3));
    fill-opacity: 0.14;
    stroke: none;
  }

  .series-label {
    font-family: var(--font-sans, system-ui, sans-serif);
    font-size: 12px;
    font-weight: 700;
    font-variant-numeric: lining-nums tabular-nums;
  }

  .series-label--primary { fill: var(--color-chart-primary, #0053B3); }
  .series-label--ref-1 { fill: var(--color-chart-ref-1, #7043AC); }
  .series-label--ref-2 { fill: var(--color-chart-ref-2, #00696F); }
  .series-label--ref-3 { fill: var(--color-chart-ref-3, #A12C66); }

  .zero-line {
    stroke: var(--color-text-muted, #454C59);
    stroke-width: 1;
  }

  .focus-line {
    stroke: var(--color-text-muted, #454C59);
    stroke-width: 1;
    stroke-dasharray: 2 3;
  }

  .plot-focus {
    outline: none;
  }

  .plot-focus:focus-visible .plot-frame {
    stroke: var(--color-focus, #005EC9);
    stroke-width: 2;
  }

  .plot-frame {
    fill: transparent;
    stroke: none;
  }

  .seg-0 { fill: var(--color-chart-primary, #0053B3); }
  .seg-1 { fill: var(--color-chart-ref-1, #7043AC); }
  .seg-2 { fill: var(--color-chart-ref-2, #00696F); }
  .seg-3 { fill: var(--color-chart-ref-3, #A12C66); }
  .seg-4 { fill: var(--color-chart-band, #DAE8FC); stroke: var(--color-chart-primary, #0053B3); stroke-width: 1; }

  .bar-group {
    outline: none;
    cursor: default;
  }

  .bar-group:focus-visible .bar-group-frame {
    stroke: var(--color-focus, #005EC9);
    stroke-width: 2;
  }

  .bar-group-frame {
    fill: transparent;
  }

  .wf-total { fill: var(--color-chart-primary, #0053B3); }
  .wf-pos { fill: var(--color-positive, #00613D); }
  .wf-neg { fill: var(--color-critical, #A51D32); }

  .wf-connector {
    stroke: var(--color-text-muted, #454C59);
    stroke-width: 1;
    stroke-dasharray: 3 3;
  }

  .bar-value {
    fill: var(--color-text, #14171D);
    font-family: var(--font-sans, system-ui, sans-serif);
    font-size: 12px;
    font-weight: 700;
    font-variant-numeric: lining-nums tabular-nums;
  }

  .tooltip-row {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    font-variant-numeric: lining-nums tabular-nums;
  }

  @keyframes pfip-draw {
    to {
      stroke-dashoffset: 0;
    }
  }

  @keyframes pfip-bar-grow {
    from {
      transform: scaleX(0);
    }
    to {
      transform: scaleX(1);
    }
  }
`;

function svgEl(tag, attrs = {}) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v !== undefined && v !== null) {
      node.setAttribute(k, String(v));
    }
  }
  return node;
}

function formatAxisTick(value, currency) {
  const symbol =
    currency === "BRL"
      ? "R$"
      : currency === "USD"
        ? "US$"
        : currency === "EUR"
          ? "€"
          : currency || "R$";
  const sign = value < 0 ? "-" : "";
  const abs = Math.abs(value);

  if (abs === 0) return `${symbol} 0`;
  if (abs >= 1_000_000) {
    const m = (abs / 1_000_000).toFixed(abs % 1_000_000 === 0 ? 0 : 1).replace(".", ",");
    return `${sign}${symbol} ${m} mi`;
  }
  if (abs >= 1_000) {
    const k = Math.round(abs / 1_000);
    return `${sign}${symbol} ${k} mil`;
  }
  return `${sign}${symbol} ${Math.round(abs)}`;
}

// Round tick values (1, 2, 2.5 or 5 × 10^n) covering [min, max].
// Left offset of a tooltip next to the pointer at `x`, inside a frame of
// `width`: right of the pointer when it fits, otherwise left of it, never past
// either edge. Measures the tooltip, whose rows can be wider than `fallback`.
function tooltipLeft(tooltip, x, width, fallback) {
  const tw = tooltip.offsetWidth || fallback;
  const right = x + 12;
  const left = right + tw <= width - 8 ? right : x - 12 - tw;
  return Math.max(8, Math.min(left, width - tw - 8));
}

function niceTicks(minVal, maxVal, target = 5) {
  let lo = Math.min(minVal, maxVal);
  let hi = Math.max(minVal, maxVal);
  if (hi - lo < 1e-12) {
    const pad = Math.abs(hi) * 0.1 || 1;
    lo -= pad;
    hi += pad;
  }
  const raw = (hi - lo) / target;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const step = (norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10) * mag;
  const first = Math.floor(lo / step + 1e-9) * step;
  const last = Math.ceil(hi / step - 1e-9) * step;
  const ticks = [];
  for (let v = first; v <= last + step / 2; v += step) {
    ticks.push(Math.abs(v) < step * 1e-9 ? 0 : v);
  }
  return { ticks, min: first, max: last, step };
}

// Fewest decimals (up to 3) that show every tick exactly.
function tickDecimals(values) {
  for (let d = 0; d < 3; d += 1) {
    if (values.every((v) => Math.abs(Number(v.toFixed(d)) - v) < 1e-9)) return d;
  }
  return 3;
}

// Every tick of one percent axis uses the same number of decimals.
function formatPctTicks(ticks) {
  const decimals = tickDecimals(ticks);
  return ticks.map((v) => `${(v === 0 ? 0 : v).toFixed(decimals).replace(".", ",")}%`);
}

// Every tick of one money axis uses the same unit (mil or mi) and decimals,
// e.g. "R$ 0", "R$ 300 mil", "R$ 600 mil".
function formatMoneyTicks(ticks, currency) {
  const symbol =
    currency === "BRL" ? "R$" : currency === "USD" ? "US$" : currency === "EUR" ? "€" : currency || "R$";
  const maxAbs = Math.max(...ticks.map((t) => Math.abs(t)));
  const [div, suffix] = maxAbs >= 1e6 ? [1e6, " mi"] : maxAbs >= 1e3 ? [1e3, " mil"] : [1, ""];
  const decimals = tickDecimals(ticks.map((t) => t / div));
  return ticks.map((t) => {
    if (t === 0) return `${symbol} 0`;
    const v = Math.abs(t / div).toFixed(decimals).replace(".", ",");
    return `${t < 0 ? "-" : ""}${symbol} ${v}${suffix}`;
  });
}

function drawYTicks(svg, ticks, labels, yAt, padLeft, plotW) {
  ticks.forEach((val, i) => {
    const y = yAt(val);
    svg.appendChild(svgEl("line", { class: "grid-line", x1: padLeft, y1: y, x2: padLeft + plotW, y2: y }));
    const lbl = svgEl("text", { class: "axis-label", x: padLeft - 8, y: y + 4, "text-anchor": "end" });
    lbl.textContent = labels[i];
    svg.appendChild(lbl);
  });
}

// Reference lines differ by color AND dash pattern, so color is never the
// only cue (`docs/interface/design/dados-e-graficos.md`).
const REF_DASHES = ["6 4", "2 4", "10 4 2 4", "1 3", "12 6", "4 2 1 2"];

function refClass(index) {
  return `ref-${(index % 3) + 1}`;
}

function niceBounds(minVal, maxVal) {
  if (minVal === maxVal) {
    const pad = Math.abs(minVal) * 0.05 || 100;
    return { min: minVal - pad, max: maxVal + pad };
  }
  const span = maxVal - minVal;
  const pad = span * 0.08;
  return { min: minVal - pad, max: maxVal + pad };
}

const BaseElement =
  typeof HTMLElement !== "undefined" ? HTMLElement : class {};

/**
 * Charts already drawn in this session, by spec id. The first draw explains
 * the chart; coming back to a screen shows it already drawn
 * (`fundamentos-visuais.md`, Movimento).
 */
const drawnCharts = new Set();

export class PfipChartElement extends BaseElement {
  static get observedAttributes() {
    return ["data-spec"];
  }

  constructor() {
    super();
    this._spec = null;
    this._hasRenderedOnce = false;
    // True from the first draw until the first frame is painted: the redraw
    // that follows the first measured width still animates.
    this._drawWindow = false;
    this._firstDraw = false;
    this._reducedMotion = false;
    this._mql = null;
    this._onMotionChange = null;
    this._resizeObserver = null;
    this._width = 640;

    if (typeof this.attachShadow === "function") {
      this._shadow = this.attachShadow({ mode: "open" });
    }
  }

  get spec() {
    return this._spec;
  }

  set spec(value) {
    this._spec = value;
    this._render();
  }

  attributeChangedCallback(name, _oldValue, newValue) {
    if (name === "data-spec" && typeof newValue === "string" && newValue) {
      try {
        this._spec = JSON.parse(newValue);
        this._render();
      } catch {
        // Ignore malformed JSON attribute.
      }
    }
  }

  connectedCallback() {
    if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
      this._mql = window.matchMedia("(prefers-reduced-motion: reduce)");
      this._reducedMotion = Boolean(this._mql.matches);
      this._onMotionChange = (event) => {
        this._reducedMotion = Boolean(event.matches);
        this._render();
      };
      if (typeof this._mql.addEventListener === "function") {
        this._mql.addEventListener("change", this._onMotionChange);
      }
    }

    if (typeof ResizeObserver !== "undefined") {
      this._resizeObserver = new ResizeObserver((entries) => {
        for (const entry of entries) {
          const w = Math.floor(entry.contentRect.width);
          if (w > 120 && Math.abs(w - this._width) > 4) {
            this._width = w;
            this._render();
          }
        }
      });
      this._resizeObserver.observe(this);
    }

    if (!this._spec) {
      const attr = this.getAttribute("data-spec");
      if (attr) {
        try {
          this._spec = JSON.parse(attr);
        } catch {
          this._spec = null;
        }
      }
    }

    this._render();
  }

  disconnectedCallback() {
    if (this._mql && this._onMotionChange && typeof this._mql.removeEventListener === "function") {
      this._mql.removeEventListener("change", this._onMotionChange);
    }
    if (this._resizeObserver) {
      this._resizeObserver.disconnect();
      this._resizeObserver = null;
    }
  }

  _render() {
    // Lustre sets the spec before inserting the element; drawing then would
    // spend the first draw off screen, at the default width.
    if (!this._shadow || !this._spec || !this.isConnected) return;
    const spec = this._spec;

    if (!this._hasRenderedOnce) {
      this._drawWindow = !(spec.id && drawnCharts.has(spec.id));
      if (spec.id) drawnCharts.add(spec.id);
      if (this._drawWindow && typeof window !== "undefined") {
        window.requestAnimationFrame(() =>
          window.requestAnimationFrame(() => {
            this._drawWindow = false;
          }),
        );
      }
    }

    this._shadow.innerHTML = "";
    const style = document.createElement("style");
    style.textContent = SHADOW_STYLES;
    this._shadow.appendChild(style);

    if (spec.discreet && spec.only_absolute) {
      const msg = document.createElement("div");
      msg.className = "discreet-empty";
      msg.setAttribute("role", "status");
      msg.textContent = "Gráfico oculto no modo discreto";
      this._shadow.appendChild(msg);
      return;
    }

    const wrap = document.createElement("div");
    wrap.className = "wrap";
    this._shadow.appendChild(wrap);

    const tooltip = document.createElement("div");
    tooltip.className = "tooltip";
    tooltip.setAttribute("role", "status");
    tooltip.setAttribute("aria-live", "polite");
    wrap.appendChild(tooltip);

    this._firstDraw = this._drawWindow;

    if (spec.kind === "line") {
      this._renderLineChart(wrap, tooltip, spec);
    } else if (spec.kind === "horizontal_bar") {
      this._renderHorizontalBarChart(wrap, tooltip, spec);
    } else if (spec.kind === "multi_line") {
      this._renderMultiLineChart(wrap, tooltip, spec);
    } else if (spec.kind === "stacked_bar") {
      this._renderStackedBarChart(wrap, tooltip, spec);
    } else if (spec.kind === "waterfall") {
      this._renderWaterfallChart(wrap, tooltip, spec);
    }

    this._hasRenderedOnce = true;
  }

  _showTooltip(tooltip, x, y, width, title, valueText, subText) {
    tooltip.innerHTML = "";
    const valEl = document.createElement("div");
    valEl.className = "tooltip-value";
    valEl.textContent = valueText;
    tooltip.appendChild(valEl);

    const subEl = document.createElement("div");
    subEl.className = "tooltip-sub";
    subEl.textContent = subText ? `${title} · ${subText}` : title;
    tooltip.appendChild(subEl);

    tooltip.style.left = `${tooltipLeft(tooltip, x, width, 190)}px`;
    tooltip.style.top = `${Math.max(4, y - 48)}px`;
    tooltip.classList.add("tooltip--visible");
  }

  _hideTooltip(tooltip) {
    tooltip.classList.remove("tooltip--visible");
  }

  // Tooltip with a title and one "label  value" row per series.
  _showRowsTooltip(tooltip, x, y, width, title, rows) {
    tooltip.innerHTML = "";
    const head = document.createElement("div");
    head.className = "tooltip-value";
    head.textContent = title;
    tooltip.appendChild(head);
    for (const [label, value] of rows) {
      const row = document.createElement("div");
      row.className = "tooltip-row";
      const l = document.createElement("span");
      l.className = "tooltip-sub";
      l.textContent = label;
      const v = document.createElement("span");
      v.textContent = value;
      row.appendChild(l);
      row.appendChild(v);
      tooltip.appendChild(row);
    }
    tooltip.style.left = `${tooltipLeft(tooltip, x, width, 210)}px`;
    tooltip.style.top = `${Math.max(4, y - 24)}px`;
    tooltip.classList.add("tooltip--visible");
  }

  _legend(items) {
    const ul = document.createElement("ul");
    ul.className = "legend";
    for (const item of items) {
      const li = document.createElement("li");
      li.className = "legend-item";
      li.appendChild(item.swatch);
      const text = document.createElement("span");
      text.textContent = item.label;
      li.appendChild(text);
      ul.appendChild(li);
    }
    return ul;
  }

  _lineSwatch(cls, dash) {
    const svg = svgEl("svg", { class: "legend-line", viewBox: "0 0 22 10", "aria-hidden": "true" });
    const attrs = { class: `series-path series-path--${cls}`, d: "M 1 5 L 21 5" };
    if (dash) attrs["stroke-dasharray"] = dash;
    svg.appendChild(svgEl("path", attrs));
    return svg;
  }

  _boxSwatch(cls) {
    const span = document.createElement("span");
    span.className = "legend-box";
    span.setAttribute("aria-hidden", "true");
    const svg = svgEl("svg", { viewBox: "0 0 10 10", width: 10, height: 10 });
    svg.appendChild(svgEl("rect", { class: cls, x: 0, y: 0, width: 10, height: 10, rx: 2 }));
    span.appendChild(svg);
    return span;
  }

  // Portfolio and references over a common period, in percent; or, with
  // `unit: "money"`, projected net worth by scenario with an optional band
  // between two percentiles (`band`: [{ iso, low, high, formatted }]).
  _renderMultiLineChart(wrap, tooltip, spec) {
    const lines = Array.isArray(spec.lines) ? spec.lines : [];
    const base = lines.length > 0 && Array.isArray(lines[0].points) ? lines[0].points : [];
    const isNum = (v) => typeof v === "number" && Number.isFinite(v);
    const money = spec.unit === "money";
    const band = Array.isArray(spec.band) ? spec.band.filter((b) => isNum(b.low) && isNum(b.high)) : [];
    const values = [
      ...lines.flatMap((l) => (l.points || []).map((p) => p.value).filter(isNum)),
      ...band.flatMap((b) => [b.low, b.high]),
    ];

    if (base.length === 0 || values.length === 0) {
      const empty = document.createElement("div");
      empty.className = "discreet-empty";
      empty.textContent = "Sem observações neste período";
      wrap.appendChild(empty);
      return;
    }

    let refIndex = 0;
    const styled = lines.map((line) => {
      if (line.primary) return { line, cls: "primary", dash: null };
      const i = refIndex;
      refIndex += 1;
      return { line, cls: refClass(i), dash: REF_DASHES[i % REF_DASHES.length] };
    });

    const legendItems = styled.map((s) => ({ label: s.line.label, swatch: this._lineSwatch(s.cls, s.dash) }));
    if (band.length > 0) {
      legendItems.push({ label: spec.band_label || "Faixa", swatch: this._boxSwatch("band-area") });
    }
    wrap.appendChild(this._legend(legendItems));

    const width = Math.max(300, this._width || 640);
    const height = 260;
    const padLeft = 60;
    const padRight = 110;
    const padTop = 16;
    const padBottom = 34;
    const plotW = Math.max(120, width - padLeft - padRight);
    const plotH = height - padTop - padBottom;

    // Signed variation series keep the zero line inside the scale.
    const scale = niceTicks(Math.min(0, ...values), Math.max(0, ...values));
    const bounds = { min: scale.min, max: scale.max };
    const range = bounds.max - bounds.min || 1;
    const n = base.length;
    // Points sit at their date, so a long gap between snapshots looks long.
    // Falls back to even spacing when a date is missing or all are equal.
    const times = base.map((p) => (typeof p.iso === "string" ? Date.parse(`${p.iso}T00:00:00Z`) : NaN));
    const t0 = times[0];
    const span = times[n - 1] - t0;
    const byTime = n > 1 && times.every((t) => Number.isFinite(t)) && span > 0;
    const xAt = (idx) => {
      if (n <= 1) return padLeft + plotW / 2;
      const frac = byTime ? (times[idx] - t0) / span : idx / (n - 1);
      return padLeft + frac * plotW;
    };
    const yAt = (val) => padTop + plotH - ((val - bounds.min) / range) * plotH;

    const svg = svgEl("svg", {
      viewBox: `0 0 ${width} ${height}`,
      role: "img",
      "aria-label": spec.title || (money ? "Projeção" : "Rentabilidade e referências"),
    });

    const tickLabels = money ? formatMoneyTicks(scale.ticks, spec.currency) : formatPctTicks(scale.ticks);
    drawYTicks(svg, scale.ticks, tickLabels, yAt, padLeft, plotW);
    if (!money) {
      const yZero = yAt(0);
      svg.appendChild(svgEl("line", { class: "zero-line", x1: padLeft, y1: yZero, x2: padLeft + plotW, y2: yZero }));
    }

    // The band under the lines, matched to the line dates.
    const indexOfIso = new Map(base.map((p, i) => [p.iso, i]));
    const bandAt = new Map();
    for (const b of band) {
      const idx = indexOfIso.get(b.iso);
      if (idx !== undefined) bandAt.set(idx, b);
    }
    if (bandAt.size > 1) {
      const idxs = [...bandAt.keys()].sort((a, b) => a - b);
      const upper = idxs.map((i, k) => `${k === 0 ? "M" : "L"} ${xAt(i).toFixed(1)} ${yAt(bandAt.get(i).high).toFixed(1)}`);
      const lower = [...idxs].reverse().map((i) => `L ${xAt(i).toFixed(1)} ${yAt(bandAt.get(i).low).toFixed(1)}`);
      svg.appendChild(svgEl("path", { class: "band-area", d: `${upper.join(" ")} ${lower.join(" ")} Z` }));
    }

    // First and last dates, plus the point nearest the middle when it has room.
    const xIndices = [0, n - 1];
    if (n > 2) {
      const mid = padLeft + plotW / 2;
      let best = 1;
      for (let i = 1; i < n - 1; i += 1) {
        if (Math.abs(xAt(i) - mid) < Math.abs(xAt(best) - mid)) best = i;
      }
      if (xAt(best) - xAt(0) >= 90 && xAt(n - 1) - xAt(best) >= 90) xIndices.splice(1, 0, best);
    }
    for (const idx of [...new Set(xIndices)]) {
      const anchor = idx === 0 ? "start" : idx === n - 1 ? "end" : "middle";
      const lbl = svgEl("text", { class: "axis-label", x: xAt(idx), y: height - 8, "text-anchor": anchor });
      lbl.textContent = base[idx].label || base[idx].date;
      svg.appendChild(lbl);
    }

    // References first, portfolio on top.
    const order = [...styled.filter((s) => !s.line.primary), ...styled.filter((s) => s.line.primary)];
    const endLabels = [];
    for (const s of order) {
      const pts = s.line.points || [];
      let d = "";
      let open = false;
      let last = null;
      pts.forEach((pt, i) => {
        if (!isNum(pt.value)) {
          open = false;
          return;
        }
        const x = xAt(i);
        const y = yAt(pt.value);
        d += `${open ? "L" : "M"} ${x.toFixed(1)} ${y.toFixed(1)} `;
        open = true;
        last = { x, y, pt };
      });
      const attrs = { class: `series-path series-path--${s.cls}`, d: d.trim() };
      if (s.dash) attrs["stroke-dasharray"] = s.dash;
      svg.appendChild(svgEl("path", attrs));
      if (last) endLabels.push({ ...last, s });
    }

    // Direct labels at the end of each line, nudged apart.
    endLabels.sort((a, b) => a.y - b.y);
    let prevY = -Infinity;
    for (const item of endLabels) {
      const y = Math.max(item.y + 4, prevY + 14);
      prevY = y;
      const t = svgEl("text", {
        class: `series-label series-label--${item.s.cls}`,
        x: padLeft + plotW + 8,
        y,
      });
      t.textContent = `${item.s.line.label} ${item.pt.formatted_value}`;
      svg.appendChild(t);
    }

    // One focus stop for the plot; arrows move between dates.
    const focusLine = svgEl("line", { class: "focus-line", x1: 0, y1: padTop, x2: 0, y2: padTop + plotH, visibility: "hidden" });
    svg.appendChild(focusLine);
    const plot = svgEl("g", {
      class: "plot-focus",
      tabindex: "0",
      role: "group",
      "aria-label": `${spec.title || "Gráfico"}: use as setas para percorrer as datas`,
    });
    plot.appendChild(svgEl("rect", { class: "plot-frame", x: padLeft, y: padTop, width: plotW, height: plotH }));
    svg.appendChild(plot);

    let active = n - 1;
    const show = (idx) => {
      active = Math.max(0, Math.min(n - 1, idx));
      const x = xAt(active);
      focusLine.setAttribute("x1", x);
      focusLine.setAttribute("x2", x);
      focusLine.setAttribute("visibility", "visible");
      const rows = styled.map((s) => {
        const pt = (s.line.points || [])[active];
        return [s.line.label, pt && isNum(pt.value) ? pt.formatted_value : "—"];
      });
      const b = bandAt.get(active);
      if (b) rows.push([spec.band_label || "Faixa", b.formatted]);
      const date = base[active].date;
      plot.setAttribute("aria-label", `${date}: ${rows.map((r) => `${r[0]} ${r[1]}`).join("; ")}`);
      this._showRowsTooltip(tooltip, x, padTop + 8, width, date, rows);
    };
    const hide = () => {
      focusLine.setAttribute("visibility", "hidden");
      this._hideTooltip(tooltip);
    };
    const idxFromEvent = (event) => {
      const rect = svg.getBoundingClientRect();
      const scale = rect.width > 0 ? width / rect.width : 1;
      const x = (event.clientX - rect.left) * scale;
      let best = 0;
      for (let i = 1; i < n; i += 1) {
        if (Math.abs(xAt(i) - x) < Math.abs(xAt(best) - x)) best = i;
      }
      return best;
    };
    plot.addEventListener("mousemove", (e) => show(idxFromEvent(e)));
    plot.addEventListener("mouseleave", hide);
    plot.addEventListener("focus", () => show(active));
    plot.addEventListener("blur", hide);
    plot.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
      if (step !== undefined) {
        e.preventDefault();
        show(active + step);
      } else if (e.key === "Home" || e.key === "End") {
        e.preventDefault();
        show(e.key === "Home" ? 0 : n - 1);
      }
    });

    wrap.appendChild(svg);
  }

  // Vertical bars from zero, stacked by segment key (e.g. income type).
  _renderStackedBarChart(wrap, tooltip, spec) {
    const groups = Array.isArray(spec.groups) ? spec.groups : [];
    const legend = Array.isArray(spec.legend) ? spec.legend : [];
    if (groups.length === 0) {
      const empty = document.createElement("div");
      empty.className = "discreet-empty";
      empty.textContent = "Sem valores neste período";
      wrap.appendChild(empty);
      return;
    }
    const segClass = new Map(legend.map((item, i) => [item.key, `seg-${Math.min(i, 4)}`]));
    const labelOf = new Map(legend.map((item) => [item.key, item.label]));
    wrap.appendChild(
      this._legend(legend.map((item) => ({ label: item.label, swatch: this._boxSwatch(segClass.get(item.key)) }))),
    );

    const width = Math.max(300, this._width || 640);
    const height = 260;
    const padLeft = 82;
    const padRight = 12;
    const padTop = 20;
    const padBottom = 34;
    const plotW = Math.max(120, width - padLeft - padRight);
    const plotH = height - padTop - padBottom;
    const scale = niceTicks(0, Math.max(...groups.map((g) => (Number.isFinite(g.total) ? g.total : 0))));
    const maxTotal = scale.max || 1;
    const yAt = (val) => padTop + plotH - (val / maxTotal) * plotH;
    const slot = plotW / groups.length;
    const barW = Math.max(6, Math.min(48, slot * 0.6));
    // Keep both endpoints, thinning only tick labels on narrow plots.
    const last = groups.length - 1;
    const labelStep = Math.ceil(56 / slot);

    const svg = svgEl("svg", {
      viewBox: `0 0 ${width} ${height}`,
      role: "img",
      "aria-label": spec.title || "Barras empilhadas",
    });
    drawYTicks(svg, scale.ticks, formatMoneyTicks(scale.ticks, spec.currency), yAt, padLeft, plotW);

    groups.forEach((group, gi) => {
      const cx = padLeft + slot * gi + slot / 2;
      const g = svgEl("g", {
        class: "bar-group",
        tabindex: "0",
        role: "button",
        "aria-label": `${group.label}: total ${group.formatted_total}; ${(group.segments || [])
          .map((s) => `${labelOf.get(s.key) || s.key} ${s.formatted_value}`)
          .join("; ")}`,
      });
      g.appendChild(svgEl("rect", { class: "bar-group-frame", x: cx - slot / 2 + 2, y: padTop, width: Math.max(4, slot - 4), height: plotH }));
      let base = 0;
      for (const seg of group.segments || []) {
        const v = Number.isFinite(seg.value) ? Math.max(0, seg.value) : 0;
        if (v <= 0) continue;
        const y1 = yAt(base + v);
        const y0 = yAt(base);
        g.appendChild(
          svgEl("rect", {
            class: segClass.get(seg.key) || "seg-4",
            x: (cx - barW / 2).toFixed(1),
            y: y1.toFixed(1),
            width: barW.toFixed(1),
            height: Math.max(1, y0 - y1).toFixed(1),
          }),
        );
        base += v;
      }
      if (gi === last || gi === 0 || (gi % labelStep === 0 && last - gi >= labelStep)) {
        const xl = svgEl("text", {
          class: "axis-label",
          x: Math.min(cx, width - 26),
          y: height - 8,
          "text-anchor": "middle",
        });
        xl.textContent = group.axis_label || group.label;
        g.appendChild(xl);
      }

      const rows = [
        ...(group.segments || []).map((s) => [labelOf.get(s.key) || s.key, s.formatted_value]),
        ["Total", group.formatted_total],
      ];
      const show = () => this._showRowsTooltip(tooltip, cx, padTop + 8, width, group.label, rows);
      const hide = () => this._hideTooltip(tooltip);
      g.addEventListener("mouseenter", show);
      g.addEventListener("focus", show);
      g.addEventListener("mouseleave", hide);
      g.addEventListener("blur", hide);
      svg.appendChild(g);
    });

    wrap.appendChild(svg);
  }

  // Opening total, signed components and closing total, all from the domain.
  _renderWaterfallChart(wrap, tooltip, spec) {
    const steps = Array.isArray(spec.steps) ? spec.steps : [];
    if (steps.length === 0) {
      const empty = document.createElement("div");
      empty.className = "discreet-empty";
      empty.textContent = "Sem decomposição neste período";
      wrap.appendChild(empty);
      return;
    }

    // Bar extents are plotting geometry only; every number shown is the
    // domain's formatted text.
    let run = 0;
    const bars = steps.map((step) => {
      const v = Number.isFinite(step.value) ? step.value : 0;
      if (step.kind === "total") {
        run = v;
        return { step, lo: Math.min(0, v), hi: Math.max(0, v), end: v, cls: "wf-total" };
      }
      const start = run;
      run += v;
      return { step, lo: Math.min(start, run), hi: Math.max(start, run), end: run, cls: v < 0 ? "wf-neg" : "wf-pos" };
    });

    const width = Math.max(300, this._width || 640);
    const height = 260;
    const padLeft = 82;
    const padRight = 12;
    const padTop = 24;
    const padBottom = 40;
    const plotW = Math.max(120, width - padLeft - padRight);
    const plotH = height - padTop - padBottom;
    const scale = niceTicks(Math.min(0, ...bars.map((b) => b.lo)), Math.max(0, ...bars.map((b) => b.hi)));
    const bounds = { min: scale.min, max: scale.max };
    const range = bounds.max - bounds.min || 1;
    const yAt = (val) => padTop + plotH - ((val - bounds.min) / range) * plotH;
    const slot = plotW / bars.length;
    const barW = Math.max(10, Math.min(64, slot * 0.6));

    const svg = svgEl("svg", {
      viewBox: `0 0 ${width} ${height}`,
      role: "img",
      "aria-label": spec.title || "Decomposição",
    });
    drawYTicks(svg, scale.ticks, formatMoneyTicks(scale.ticks, spec.currency), yAt, padLeft, plotW);
    svg.appendChild(svgEl("line", { class: "zero-line", x1: padLeft, y1: yAt(0), x2: padLeft + plotW, y2: yAt(0) }));

    bars.forEach((bar, i) => {
      const cx = padLeft + slot * i + slot / 2;
      const yTop = yAt(bar.hi);
      const yBottom = yAt(bar.lo);
      const g = svgEl("g", {
        class: "bar-group",
        tabindex: "0",
        role: "button",
        "aria-label": `${bar.step.label}: ${bar.step.formatted_value}`,
      });
      g.appendChild(svgEl("rect", { class: "bar-group-frame", x: cx - slot / 2 + 2, y: padTop, width: Math.max(4, slot - 4), height: plotH }));
      g.appendChild(
        svgEl("rect", {
          class: bar.cls,
          x: (cx - barW / 2).toFixed(1),
          y: yTop.toFixed(1),
          width: barW.toFixed(1),
          height: Math.max(1, yBottom - yTop).toFixed(1),
          rx: 3,
        }),
      );
      const value = svgEl("text", { class: "bar-value", x: cx, y: Math.max(12, yTop - 6), "text-anchor": "middle" });
      value.textContent = bar.step.formatted_value;
      g.appendChild(value);
      const name = svgEl("text", { class: "axis-label", x: cx, y: height - 10, "text-anchor": "middle" });
      name.textContent = bar.step.label;
      g.appendChild(name);

      if (i < bars.length - 1) {
        const yEnd = yAt(bar.end);
        svg.appendChild(
          svgEl("line", { class: "wf-connector", x1: cx + barW / 2, y1: yEnd, x2: cx + slot - barW / 2, y2: yEnd }),
        );
      }

      const show = () => this._showTooltip(tooltip, cx, yTop, width, bar.step.label, bar.step.formatted_value, "");
      const hide = () => this._hideTooltip(tooltip);
      g.addEventListener("mouseenter", show);
      g.addEventListener("focus", show);
      g.addEventListener("mouseleave", hide);
      g.addEventListener("blur", hide);
      svg.appendChild(g);
    });

    wrap.appendChild(svg);
  }

  _renderLineChart(wrap, tooltip, spec) {
    const points = Array.isArray(spec.points) ? spec.points : [];
    const validPoints = points.filter((p) => typeof p.value === "number" && Number.isFinite(p.value));

    if (validPoints.length === 0) {
      const empty = document.createElement("div");
      empty.className = "discreet-empty";
      empty.textContent = "Sem observações neste período";
      wrap.appendChild(empty);
      return;
    }

    const width = Math.max(300, this._width || 640);
    const height = 240;
    const padLeft = 82;
    const padRight = 24;
    const padTop = 28;
    const padBottom = 34;
    const plotW = Math.max(120, width - padLeft - padRight);
    const plotH = height - padTop - padBottom;

    const values = validPoints.map((p) => p.value);
    const rawMin = Math.min(...values);
    const rawMax = Math.max(...values);
    const bounds = niceBounds(rawMin, rawMax);
    const range = bounds.max - bounds.min || 1;

    const xAt = (idx) => {
      if (points.length <= 1) return padLeft + plotW / 2;
      return padLeft + (idx / (points.length - 1)) * plotW;
    };
    const yAt = (val) => padTop + plotH - ((val - bounds.min) / range) * plotH;

    const svg = svgEl("svg", {
      viewBox: `0 0 ${width} ${height}`,
      role: "img",
      "aria-label": spec.title || "Gráfico de evolução",
    });

    // Horizontal gridlines & Y ticks (bottom, mid, top)
    const tickCount = 3;
    for (let i = 0; i < tickCount; i += 1) {
      const frac = i / (tickCount - 1);
      const val = bounds.min + frac * range;
      const y = yAt(val);
      svg.appendChild(
        svgEl("line", {
          class: "grid-line",
          x1: padLeft,
          y1: y,
          x2: padLeft + plotW,
          y2: y,
        }),
      );
      const lbl = svgEl("text", {
        class: "axis-label",
        x: padLeft - 8,
        y: y + 4,
        "text-anchor": "end",
      });
      lbl.textContent = formatAxisTick(val, spec.currency);
      svg.appendChild(lbl);
    }

    // X-axis labels (first, middle if >=3, last)
    const xIndices =
      points.length <= 2
        ? points.map((_, idx) => idx)
        : [0, Math.floor((points.length - 1) / 2), points.length - 1];
    const uniqueX = [...new Set(xIndices)];
    for (const idx of uniqueX) {
      const anchor =
        idx === 0 ? "start" : idx === points.length - 1 ? "end" : "middle";
      const lbl = svgEl("text", {
        class: "axis-label",
        x: xAt(idx),
        y: height - 8,
        "text-anchor": anchor,
      });
      lbl.textContent = points[idx].label || points[idx].date;
      svg.appendChild(lbl);
    }

    // Build path segments, breaking on null gaps
    let d = "";
    let segmentOpen = false;
    let totalLengthApprox = 0;
    let prevX = 0;
    let prevY = 0;
    let latestIdx = -1;

    for (let i = 0; i < points.length; i += 1) {
      const pt = points[i];
      if (typeof pt.value !== "number" || !Number.isFinite(pt.value)) {
        segmentOpen = false;
        continue;
      }
      const x = xAt(i);
      const y = yAt(pt.value);
      if (!segmentOpen) {
        d += `M ${x.toFixed(1)} ${y.toFixed(1)} `;
        segmentOpen = true;
      } else {
        d += `L ${x.toFixed(1)} ${y.toFixed(1)} `;
        totalLengthApprox += Math.hypot(x - prevX, y - prevY);
      }
      prevX = x;
      prevY = y;
      latestIdx = i;
    }

    const pathAttrs = { class: "line-path", d: d.trim() };
    const shouldAnimate = !this._reducedMotion && this._firstDraw && totalLengthApprox > 0;
    if (shouldAnimate) {
      pathAttrs.class = "line-path line-path--animate";
      pathAttrs["stroke-dasharray"] = totalLengthApprox.toFixed(1);
      pathAttrs["stroke-dashoffset"] = totalLengthApprox.toFixed(1);
    }
    svg.appendChild(svgEl("path", pathAttrs));

    // Focusable / hoverable points
    for (let i = 0; i < points.length; i += 1) {
      const pt = points[i];
      if (typeof pt.value !== "number" || !Number.isFinite(pt.value)) continue;
      const x = xAt(i);
      const y = yAt(pt.value);
      const isLatest = i === latestIdx;

      const hit = svgEl("circle", {
        class: "point-hit",
        cx: x,
        cy: y,
        r: 12,
        tabindex: "0",
        role: "button",
        "aria-label": `${pt.date}: ${pt.formatted_value}${pt.partial_coverage ? " (cobertura parcial)" : ""}`,
      });

      const dot = svgEl("circle", {
        class: isLatest ? "point-dot point-dot--latest" : "point-dot",
        cx: x,
        cy: y,
        r: isLatest ? 4.5 : 3,
      });

      const show = () =>
        this._showTooltip(
          tooltip,
          x,
          y,
          width,
          pt.date,
          pt.formatted_value,
          pt.partial_coverage ? "Cobertura parcial" : "",
        );
      const hide = () => this._hideTooltip(tooltip);

      hit.addEventListener("mouseenter", show);
      hit.addEventListener("focus", show);
      hit.addEventListener("mouseleave", hide);
      hit.addEventListener("blur", hide);

      svg.appendChild(hit);
      svg.appendChild(dot);

      if (isLatest) {
        const latestText = svgEl("text", {
          class: "latest-label",
          x: Math.min(x, padLeft + plotW),
          y: Math.max(14, y - 10),
          "text-anchor": "end",
        });
        latestText.textContent = pt.formatted_value;
        svg.appendChild(latestText);
      }
    }

    wrap.appendChild(svg);
  }

  _renderHorizontalBarChart(wrap, tooltip, spec) {
    const items = Array.isArray(spec.items) ? spec.items : [];
    if (items.length === 0) {
      const empty = document.createElement("div");
      empty.className = "discreet-empty";
      empty.textContent = "Sem itens para compor o gráfico";
      wrap.appendChild(empty);
      return;
    }

    const width = Math.max(280, this._width || 420);
    const rowHeight = 52;
    const barHeight = 14;
    const padX = 4;
    const padTop = 8;
    const height = padTop + items.length * rowHeight + 8;
    const trackW = Math.max(120, width - padX * 2);

    const maxPct = Math.max(
      1,
      ...items.map((it) =>
        typeof it.share_pct === "number" && Number.isFinite(it.share_pct)
          ? Math.max(0, it.share_pct)
          : 0,
      ),
    );
    const scaleMax = Math.max(maxPct, 100) <= 100 ? Math.max(maxPct, 20) : maxPct;
    const shouldAnimate = !this._reducedMotion && this._firstDraw;

    const svg = svgEl("svg", {
      viewBox: `0 0 ${width} ${height}`,
      role: "img",
      "aria-label": spec.title || "Gráfico de composição",
    });

    items.forEach((item, index) => {
      const yBase = padTop + index * rowHeight;
      const pct =
        typeof item.share_pct === "number" && Number.isFinite(item.share_pct)
          ? Math.max(0, item.share_pct)
          : 0;
      const barW = Math.max(pct > 0 ? 4 : 0, (pct / scaleMax) * trackW);

      const valueDisplay = spec.discreet ? "•••" : item.formatted_value;
      const accessibleValue = spec.discreet ? "Valor oculto" : item.formatted_value;
      const metaText = `${item.formatted_pct} · ${valueDisplay}`;

      const g = svgEl("g", {
        class: "bar-row",
        tabindex: "0",
        role: "button",
        "aria-label": `${item.label}: ${item.formatted_pct}, ${accessibleValue}`,
      });

      const nameEl = svgEl("text", {
        class: "bar-name",
        x: padX,
        y: yBase + 14,
      });
      nameEl.textContent = item.label;
      g.appendChild(nameEl);

      const metaEl = svgEl("text", {
        class: "bar-meta",
        x: padX + trackW,
        y: yBase + 14,
        "text-anchor": "end",
      });
      metaEl.textContent = metaText;
      g.appendChild(metaEl);

      g.appendChild(
        svgEl("rect", {
          class: "bar-track",
          x: padX,
          y: yBase + 22,
          width: trackW,
          height: barHeight,
          rx: barHeight / 2,
          ry: barHeight / 2,
        }),
      );

      if (barW > 0) {
        g.appendChild(
          svgEl("rect", {
            class: shouldAnimate ? "bar-fill bar-fill--animate" : "bar-fill",
            x: padX,
            y: yBase + 22,
            width: barW.toFixed(1),
            height: barHeight,
            rx: barHeight / 2,
            ry: barHeight / 2,
          }),
        );
      }

      const show = () =>
        this._showTooltip(
          tooltip,
          Math.min(padX + barW, width - 160),
          yBase + 22,
          width,
          item.label,
          `${item.formatted_pct}`,
          valueDisplay,
        );
      const hide = () => this._hideTooltip(tooltip);

      g.addEventListener("mouseenter", show);
      g.addEventListener("focus", show);
      g.addEventListener("mouseleave", hide);
      g.addEventListener("blur", hide);

      svg.appendChild(g);
    });

    wrap.appendChild(svg);
  }
}

export function registerChartElement() {
  if (
    typeof customElements !== "undefined" &&
    !customElements.get("pfip-chart")
  ) {
    customElements.define("pfip-chart", PfipChartElement);
  }
}

// Auto-register when loaded in a browser environment.
registerChartElement();
