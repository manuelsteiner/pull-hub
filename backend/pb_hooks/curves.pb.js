/// <reference path="../pb_data/types.d.ts" />
// A plain page for looking at shots and their weight curves until the real
// backend has its own: GET /pull/shots (latest 30), GET /pull/shots?n=100.
// Read-only and without login: the test backend is on the LAN only.

routerAdd("GET", "/pull/shots", (e) => {
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const n = Math.min(200, Math.max(1, parseInt(e.request.url.query().get("n") || "30", 10) || 30));
  const shots = $app.findRecordsByFilter("shots", "", "-started_at,-created", n, 0);

  // Flow in g/s from a least-squares line over about 1 s around each sample.
  const flowOf = (s) => {
    const out = [];
    for (let i = 0; i < s.length; i++) {
      let a = i, b = i;
      while (a > 0 && s[i][0] - s[a - 1][0] <= 5) a--;
      while (b < s.length - 1 && s[b + 1][0] - s[i][0] <= 5) b++;
      const k = b - a + 1;
      if (k < 3) { out.push(null); continue; }
      let st = 0, sw = 0, stt = 0, stw = 0;
      for (let j = a; j <= b; j++) {
        const t = s[j][0] / 10, w = s[j][1] / 10;
        st += t; sw += w; stt += t * t; stw += t * w;
      }
      const d = k * stt - st * st;
      out.push(d > 0 ? Math.max(0, (k * stw - st * sw) / d) : null);
    }
    return out;
  };

  // pull-web's derived values, algorithm 1 (crates/pull-domain/src/curve.rs).
  const slope = (s, from, to) => {
    let k = 0, st = 0, sw = 0, stt = 0, stw = 0, t0 = null, t1 = null;
    for (let i = 0; i < s.length; i++) {
      const t = s[i][0], w = s[i][1];
      if (t < from || t > to) continue;
      k++; st += t / 10; sw += w / 10; stt += (t / 10) * (t / 10); stw += (t / 10) * (w / 10);
      if (t0 === null) t0 = t;
      t1 = t;
    }
    if (k < 3 || t1 - t0 < 3) return null;
    const d = k * stt - st * st;
    return d > 0 ? (k * stw - st * sw) / d : null;
  };
  // The curve runs on for the ~3 s drip after the stop (the ShotStopper sends
  // until FF14): mean and end flow end where the valve closed (`stopDs`, the
  // shot's duration on the same clock), so the drip does not dilute them.
  const derived = (all, stopDs) => {
    const s = stopDs > 0 ? all.filter((x) => x[0] <= stopDs) : all;
    if (s.length < 2) return null;
    let fd = -1;
    for (let i = 0; i < s.length && fd < 0; i++) {
      if (s[i][1] < 10) continue;
      let ok = true;
      for (let j = i + 1; j < s.length && s[j][0] - s[i][0] <= 10; j++) if (s[j][1] < 10) { ok = false; break; }
      if (ok) fd = i;
    }
    if (fd < 0) return null;
    const last = s[s.length - 1], first = s[fd];
    const r2 = (v) => (v === null ? null : Math.round(v * 100) / 100);
    const span = (last[0] - first[0]) / 10;
    let peak = null;
    for (let i = fd; i < s.length; i++) {
      const f = slope(s, s[i][0] - 10, s[i][0] + 10);
      if (f !== null && (peak === null || f > peak)) peak = f;
    }
    return {
      first_drops_ds: first[0],
      mean_flow: span >= 1 ? r2((last[1] - first[1]) / 10 / span) : null,
      peak_flow: r2(peak),
      end_flow: r2(slope(s, last[0] - 20, last[0])),
    };
  };
  const fmt = (v, unit) => (v === null ? "–" : `${v.toFixed(1)} ${unit}`);

  const chart = (s) => {
    const W = 560, H = 200, P = 28;
    const tMax = Math.max(10, s[s.length - 1][0] / 10);
    const wMax = Math.max(10, ...s.map((x) => x[1] / 10)) * 1.1;
    const flow = flowOf(s);
    const fMax = Math.max(1, ...flow.filter((f) => f !== null)) * 1.2;
    const x = (t) => P + (t / tMax) * (W - 2 * P);
    const yw = (w) => H - P - (w / wMax) * (H - 2 * P);
    const yf = (f) => H - P - (f / fMax) * (H - 2 * P);
    const wLine = s.map((p) => `${x(p[0] / 10).toFixed(1)},${yw(Math.max(0, p[1] / 10)).toFixed(1)}`).join(" ");
    const fLine = s.map((p, i) => (flow[i] === null ? "" : `${x(p[0] / 10).toFixed(1)},${yf(flow[i]).toFixed(1)}`)).filter(Boolean).join(" ");
    let grid = "";
    for (let t = 0; t <= tMax; t += 5) {
      grid += `<line x1="${x(t)}" y1="${P}" x2="${x(t)}" y2="${H - P}" class="g"/><text x="${x(t)}" y="${H - 10}" class="l" text-anchor="middle">${t}s</text>`;
    }
    return `<svg viewBox="0 0 ${W} ${H}" role="img">${grid}
      <text x="${P}" y="${P - 10}" class="l">${wMax.toFixed(0)} g</text>
      <text x="${W - P}" y="${P - 10}" class="l f" text-anchor="end">${fMax.toFixed(1)} g/s</text>
      <polyline points="${fLine}" class="fl"/><polyline points="${wLine}" class="wl"/></svg>`;
  };

  let rows = "";
  for (const shot of shots) {
    let bean = "";
    const bid = shot.getString("bean");
    if (bid) {
      try { bean = $app.findRecordById("beans", bid).getString("name"); } catch (_) {}
    }
    let curve = null;
    try { curve = $app.findFirstRecordByData("shot_curves", "shot", shot.id); } catch (_) {}
    const started = shot.getString("started_at") || shot.getString("created");
    const y = shot.getInt("yield_dg");
    const facts = [
      esc(started.slice(0, 16).replace("T", " ")),
      esc(bean || "no bean"),
      `${(shot.getInt("duration_ds") / 10).toFixed(1)} s`,
      y ? `${(y / 10).toFixed(1)} g` : "no yield",
      esc(shot.getString("stopped_by")),
    ].join(" · ");
    let body = `<p class="m">no curve</p>`;
    if (curve) {
      const s = JSON.parse(curve.getString("samples"));
      const got = curve.getInt("n"), total = curve.getInt("samples_total");
      const lost = total - got;
      const d = derived(s, shot.getInt("duration_ds"));
      const nums = d
        ? `First drops ${(d.first_drops_ds / 10).toFixed(1)} s · mean ${fmt(d.mean_flow, "g/s")} · peak ${fmt(d.peak_flow, "g/s")} · end ${fmt(d.end_flow, "g/s")}`
        : "No first drops";
      body = chart(s) + `<p class="m">${nums}</p><p class="m${lost > 0 ? " warn" : ""}">${got} of ${total} samples${lost > 0 ? `, ${lost} lost` : ""}</p>`;
    }
    rows += `<section><h2>${facts}</h2>${body}</section>`;
  }

  return e.html(200, `<!doctype html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>PULL shots</title>
<style>
:root{--bg:#fff;--fg:#1a1a19;--mute:#8c877f;--line:#e4e1dc;--w:#1a1a19;--f:#c9a97a;--warn:#c47a2c}
@media (prefers-color-scheme:dark){:root{--bg:#0d0d0c;--fg:#f2efe9;--mute:#8c877f;--line:#2a2927;--w:#f2efe9;--f:#c9a97a;--warn:#e3a65b}}
body{background:var(--bg);color:var(--fg);font:15px/1.4 system-ui,sans-serif;margin:0 auto;max-width:640px;padding:16px}
h1{font-size:20px}h2{font-size:14px;font-weight:600;margin:0 0 4px}section{border-top:1px solid var(--line);padding:14px 0}
svg{width:100%;height:auto}.g{stroke:var(--line)}.l{fill:var(--mute);font-size:11px}.l.f{fill:var(--f)}
.wl{fill:none;stroke:var(--w);stroke-width:2}.fl{fill:none;stroke:var(--f);stroke-width:1.5}
.m{color:var(--mute);font-size:13px;margin:2px 0}.warn{color:var(--warn)}
</style></head><body><h1>Shots</h1>
<p class="m">Weight (g) and flow (g/s, crema, smoothed over about 1 s). Latest ${shots.length}; <a href="?n=100">more</a>.</p>
${rows || "<p>No shots yet.</p>"}</body></html>`);
});
