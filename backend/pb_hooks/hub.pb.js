/// <reference path="../pb_data/types.d.ts" />
// Hub API. All routes need `Authorization: Bearer <hub token>` (see `pocketbase hub-add`).
// Contract: docs/hub-api.md.

// Beans, phone pick, time zone, latest firmware version and a state version.
routerAdd("GET", "/hub/state", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  const hub = lib.authHub(e);
  hub.set("last_seen", new Date().toISOString());
  const fwHeader = e.request.header.get("X-Firmware-Version");
  if (fwHeader) hub.set("firmware", fwHeader.slice(0, 40));
  $app.saveNoValidate(hub);
  const body = lib.state(hub.id);
  body.server_time = Math.floor(Date.now() / 1000);
  return e.json(200, body);
});

// Create a shot with a client-generated id. Idempotent: the same id from the
// same hub again is a 200, from another hub a 409.
routerAdd("POST", "/hub/shots", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  const hub = lib.authHub(e);
  const b = e.requestInfo().body || {};
  if (typeof b.id !== "string" || !lib.ID_RE.test(b.id)) throw new BadRequestError("id must be 15 characters [a-z0-9].");

  let existing = null;
  try {
    existing = $app.findRecordById("shots", b.id);
  } catch (_) {}
  if (existing) {
    if (existing.getString("hub") === hub.id) return e.json(200, { id: b.id, created: false });
    throw new ApiError(409, "Shot id already used by another hub.");
  }

  if (!["stopper", "paddle", "hub"].includes(b.stopped_by)) throw new BadRequestError("stopped_by must be 'stopper', 'paddle' or 'hub'.");
  const rec = new Record($app.findCollectionByNameOrId("shots"));
  rec.set("id", b.id);
  rec.set("hub", hub.id);
  rec.set("duration_ds", lib.intField(b, "duration_ds"));
  rec.set("yield_dg", lib.intField(b, "yield_dg", { optional: true }) ?? 0);
  rec.set("target_g", lib.intField(b, "target_g", { optional: true }) ?? 0);
  rec.set("stopped_by", b.stopped_by);
  const startedAt = lib.intField(b, "started_at", { optional: true });
  if (startedAt !== null) rec.set("started_at", lib.isoOf(startedAt));
  const beanKnown = lib.setBean(rec, b.bean_id);
  lib.applyBeanDefaults(rec);
  $app.save(rec);
  return e.json(201, { id: b.id, created: true, bean_missing: !beanKnown });
});

// Corrections: bean picked after the shot, final yield from the ShotStopper.
routerAdd("PATCH", "/hub/shots/{id}", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  const hub = lib.authHub(e);
  const id = e.request.pathValue("id");
  let rec;
  try {
    rec = $app.findRecordById("shots", id);
  } catch (_) {
    throw new NotFoundError("Unknown shot.");
  }
  if (rec.getString("hub") !== hub.id) throw new NotFoundError("Unknown shot.");
  const b = e.requestInfo().body || {};
  let beanKnown = true;
  if ("bean_id" in b) {
    beanKnown = lib.setBean(rec, b.bean_id);
    lib.applyBeanDefaults(rec);
  }
  if ("yield_dg" in b) rec.set("yield_dg", lib.intField(b, "yield_dg"));
  $app.save(rec);
  return e.json(200, { id, bean_missing: !beanKnown });
});

// Server-sent events: `event: state` with the state version whenever beans,
// the phone pick or the firmware change (checked every second), a comment
// ping every 15 s. The stream ends after 10 minutes; the hub reconnects.
routerAdd("GET", "/hub/events", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  const hub = lib.authHub(e);
  const res = e.response;
  res.header().set("Content-Type", "text/event-stream");
  res.header().set("Cache-Control", "no-cache");
  res.header().set("X-Accel-Buffering", "no");
  res.writeHeader(200);
  const send = (s) => {
    res.write(toBytes(s));
    e.flush();
  };
  const until = Date.now() + 10 * 60 * 1000;
  let last = "";
  let lastWrite = 0;
  send("retry: 3000\n\n");
  while (Date.now() < until && !e.request.context().err()) {
    const v = lib.state(hub.id).version;
    if (v !== last) {
      send(`event: state\ndata: ${JSON.stringify({ version: v })}\n\n`);
      last = v;
      lastWrite = Date.now();
    } else if (Date.now() - lastWrite > 15000) {
      send(": ping\n\n");
      lastWrite = Date.now();
    }
    sleep(1000);
  }
});

// Latest firmware: 200 with version, sha256, size and download path; 204 when none.
routerAdd("GET", "/hub/firmware", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  lib.authHub(e);
  const fw = lib.latestFirmware();
  if (!fw) return e.noContent(204);
  const fsys = $app.newFilesystem();
  try {
    const key = fw.baseFilesPath() + "/" + fw.getString("file");
    return e.json(200, {
      version: fw.getString("version"),
      sha256: fw.getString("sha256"),
      size: fsys.attributes(key).size,
      notes: fw.getString("notes"),
      download: `/hub/firmware/${fw.id}/download`,
    });
  } finally {
    fsys.close();
  }
});

// The image itself, for the hub's token only.
routerAdd("GET", "/hub/firmware/{id}/download", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  lib.authHub(e);
  let fw;
  try {
    fw = $app.findRecordById("firmware", e.request.pathValue("id"));
  } catch (_) {
    throw new NotFoundError("Unknown firmware.");
  }
  const fsys = $app.newFilesystem();
  try {
    const key = fw.baseFilesPath() + "/" + fw.getString("file");
    fsys.serve(e.response, e.request, key, `pull-${fw.getString("version")}.bin`);
  } finally {
    fsys.close();
  }
});

// A bean's bag image, fitted into the ready screen's slot (PNG or WebP as uploaded).
routerAdd("GET", "/hub/beans/{id}/image", (e) => {
  const lib = require(`${__hooks}/lib/hub.js`);
  lib.authHub(e);
  let bean;
  try {
    bean = $app.findRecordById("beans", e.request.pathValue("id"));
  } catch (_) {
    throw new NotFoundError("Unknown bean.");
  }
  const name = bean.getString("hub_image");
  if (!name) throw new NotFoundError("No image.");
  const dir = bean.baseFilesPath();
  const thumb = `${dir}/thumbs_${name}/${lib.HUB_IMAGE_THUMB}_${name}`;
  const fsys = $app.newFilesystem();
  try {
    if (!fsys.exists(thumb)) fsys.createThumb(`${dir}/${name}`, thumb, lib.HUB_IMAGE_THUMB);
    fsys.serve(e.response, e.request, thumb, name);
  } finally {
    fsys.close();
  }
});
