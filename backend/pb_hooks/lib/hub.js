// Shared helpers for the /hub/* routes. PocketBase runs every handler in its
// own JS VM, so handlers `require()` this file instead of sharing globals.

const ID_RE = /^[a-z0-9]{15}$/;

/** The hub record for the request's bearer token, or a 401. */
function authHub(e) {
  const m = (e.request.header.get("Authorization") || "").match(/^Bearer\s+(\S+)$/);
  if (!m) throw new UnauthorizedError("Missing bearer token.");
  try {
    return $app.findFirstRecordByData("hubs", "token_hash", $security.sha256(m[1]));
  } catch (_) {
    throw new UnauthorizedError("Unknown hub token.");
  }
}

/** Unix seconds of a date field, or null when empty. */
function unix(record, field) {
  const d = record.getDateTime(field);
  return d.isZero() ? null : d.unix();
}

/** Unix seconds of a stored date string ("2026-11-20 08:00:00.000Z"), or null. */
function unixOf(s) {
  if (!s) return null;
  const t = Date.parse(String(s).replace(" ", "T"));
  return isNaN(t) ? null : Math.floor(t / 1000);
}

function isoOf(unixSeconds) {
  return new Date(unixSeconds * 1000).toISOString();
}

/** Everything the hub needs to build its carousel. */
function state(hubId) {
  const hub = $app.findRecordById("hubs", hubId);
  const beans = $app.findRecordsByFilter("beans", "archived = false", "created", 0, 0);

  // Last pull per bean, over all hubs.
  const rows = arrayOf(new DynamicModel({ bean: "", t: "" }));
  $app.db()
    .newQuery("SELECT bean, MAX(CASE WHEN started_at != '' THEN started_at ELSE created END) AS t FROM shots WHERE bean != '' GROUP BY bean")
    .all(rows);
  const pulled = {};
  for (const r of rows) pulled[r.bean] = unixOf(r.t);

  const pickBean = hub.getString("pick_bean");
  const body = {
    tz_offset_s: hub.getInt("tz_offset_s"),
    tz: hub.getString("tz"),
    beans: beans.map((b) => ({
      id: b.id,
      name: b.getString("name"),
      origin: b.getString("origin"),
      target_g: b.getInt("target_g"),
      added_at: unix(b, "created"),
      last_pulled_at: pulled[b.id] ?? null,
      // The file name changes with every upload, so the path doubles as its version.
      image: b.getString("hub_image") ? `/hub/beans/${b.id}/image?v=${encodeURIComponent(b.getString("hub_image"))}` : null,
    })),
    pick: pickBean ? { bean_id: pickBean, at: unix(hub, "pick_at") } : null,
  };
  body.version = $security.sha256(JSON.stringify(body)).slice(0, 16);
  return body;
}

/** Size of the bag image the hub gets (fits the ready screen's target slot). */
const HUB_IMAGE_THUMB = "132x112f";

/** Validate and apply a bean id; unknown beans are dropped (returns false). */
function setBean(rec, beanId) {
  if (beanId === null || beanId === undefined || beanId === "") {
    rec.set("bean", "");
    return true;
  }
  if (typeof beanId !== "string") throw new BadRequestError("bean_id must be a string or null.");
  try {
    $app.findRecordById("beans", beanId);
  } catch (_) {
    rec.set("bean", "");
    return false;
  }
  rec.set("bean", beanId);
  return true;
}

/**
 * Defaults for what the hub cannot measure: the bean's dose, and the grind of
 * the last shot with this bean (the setting carries over until changed). A new
 * bag starts from the last grind of an earlier bag of the same coffee (same
 * name and roaster). Applied when the shot arrives and when the hub corrects
 * its bean.
 */
function applyBeanDefaults(rec) {
  const beanId = rec.getString("bean");
  if (!beanId) return;
  const bean = $app.findRecordById("beans", beanId);
  rec.set("dose_g", bean.getFloat("dose_g"));
  const last = (filter, params) => {
    const found = $app.findRecordsByFilter("shots", `${filter} && grind != '' && id != {:id}`, "-started_at,-created", 1, 0,
      { id: rec.id, ...params });
    return found.length ? found[0].getString("grind") : "";
  };
  const grind = last("bean = {:bean}", { bean: beanId })
    || last("bean.name = {:name} && bean.roaster = {:roaster}", { name: bean.getString("name"), roaster: bean.getString("roaster") });
  rec.set("grind", grind);
}

function intField(b, name, { optional = false } = {}) {
  const v = b[name];
  if (v === null || v === undefined) {
    if (optional) return null;
    throw new BadRequestError(`${name} is required.`);
  }
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0) throw new BadRequestError(`${name} must be a non-negative integer.`);
  return v;
}

// Weight curve rules, identical to pull-web (crates/pull-domain/src/curve.rs):
// 2-3000 samples [t, w] of integers; t from 0 to duration_ds + 100 (6000 when the
// duration is 0), never going back; w from -1000 to 20000 (0.1 g);
// samples_total >= the samples sent (missing or null: the number sent).
const CURVE_MAX = 3000;

// Validate a curve from the hub; null if it is not usable (the shot is kept anyway).
function parseCurve(samples, total, durationDs) {
  if (!Array.isArray(samples) || samples.length < 2 || samples.length > CURVE_MAX) return null;
  const tMax = durationDs > 0 ? durationDs + 100 : 6000;
  let last = 0;
  for (const s of samples) {
    if (!Array.isArray(s) || s.length !== 2) return null;
    const [t, w] = s;
    if (!Number.isInteger(t) || !Number.isInteger(w) || t < last || t > tMax || w < -1000 || w > 20000) return null;
    last = t;
  }
  const n = samples.length;
  if (total === undefined || total === null) total = n;
  if (!Number.isInteger(total) || total < n) return null;
  return { samples, n, total };
}

// Store (or replace) a shot's curve; returns false when the curve was ignored
// (the reason goes to the log only).
function saveCurve(shot, samples, total) {
  const c = parseCurve(samples, total, shot.getInt("duration_ds"));
  if (!c) {
    $app.logger().warn("weight curve ignored", "shot", shot.id);
    return false;
  }
  let rec;
  try {
    rec = $app.findFirstRecordByData("shot_curves", "shot", shot.id);
  } catch (_) {
    rec = new Record($app.findCollectionByNameOrId("shot_curves"));
    rec.set("shot", shot.id);
  }
  rec.set("samples", c.samples);
  rec.set("n", c.n);
  rec.set("samples_total", c.total);
  $app.save(rec);
  return true;
}

module.exports = { HUB_IMAGE_THUMB, ID_RE, authHub, state, setBean, applyBeanDefaults, intField, isoOf, saveCurve };
