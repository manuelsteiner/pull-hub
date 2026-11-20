/// <reference path="../pb_data/types.d.ts" />
// PULL schema: beans, hubs, shots, firmware.
// API rules stay closed (superusers only); the hub uses the /hub/* routes in
// pb_hooks/hub.pb.js, the phone app gets its own rules later.

migrate((app) => {
  const autodates = [
    { name: "created", type: "autodate", onCreate: true, onUpdate: false },
    { name: "updated", type: "autodate", onCreate: true, onUpdate: true },
  ];

  const beans = new Collection({
    type: "base",
    name: "beans",
    fields: [
      { name: "name", type: "text", required: true, max: 80 },
      { name: "origin", type: "text", max: 120 },
      { name: "target_g", type: "number", required: true, onlyInt: true, min: 1, max: 255 },
      { name: "archived", type: "bool" },
      ...autodates,
    ],
  });
  app.save(beans);

  const hubs = new Collection({
    type: "base",
    name: "hubs",
    fields: [
      { name: "name", type: "text", required: true, max: 60 },
      // sha256 of the hub's bearer token; the token itself is shown once by `pocketbase hub-add`.
      { name: "token_hash", type: "text", required: true, hidden: true, min: 64, max: 64 },
      // Local time offset for "PULLED YESTERDAY" tags (seconds east of UTC).
      { name: "tz_offset_s", type: "number", onlyInt: true, min: -50400, max: 50400 },
      // The phone's pick for this hub, and when it was made.
      { name: "pick_bean", type: "relation", collectionId: beans.id, maxSelect: 1, cascadeDelete: false },
      { name: "pick_at", type: "date" },
      { name: "last_seen", type: "date" },
      { name: "firmware", type: "text", max: 40 },
      ...autodates,
    ],
    indexes: ["CREATE UNIQUE INDEX idx_hubs_token_hash ON hubs (token_hash)"],
  });
  app.save(hubs);

  const shots = new Collection({
    type: "base",
    name: "shots",
    fields: [
      { name: "hub", type: "relation", collectionId: hubs.id, maxSelect: 1, required: true, cascadeDelete: false },
      { name: "bean", type: "relation", collectionId: beans.id, maxSelect: 1, cascadeDelete: false },
      { name: "started_at", type: "date" },
      { name: "duration_ds", type: "number", onlyInt: true, min: 0, required: true },
      // 0 = unknown (the scale did not report one)
      { name: "yield_dg", type: "number", onlyInt: true, min: 0 },
      { name: "target_g", type: "number", onlyInt: true, min: 0 },
      { name: "stopped_by", type: "select", values: ["stopper", "paddle"], maxSelect: 1, required: true },
      ...autodates,
    ],
    indexes: ["CREATE INDEX idx_shots_bean_started ON shots (bean, started_at)"],
  });
  app.save(shots);

  const firmware = new Collection({
    type: "base",
    name: "firmware",
    fields: [
      { name: "version", type: "text", required: true, max: 40 },
      { name: "file", type: "file", required: true, maxSelect: 1, maxSize: 8 * 1024 * 1024 },
      { name: "sha256", type: "text", required: true, min: 64, max: 64 },
      { name: "notes", type: "text", max: 2000 },
      ...autodates,
    ],
    indexes: ["CREATE UNIQUE INDEX idx_firmware_version ON firmware (version)"],
  });
  app.save(firmware);
}, (app) => {
  for (const name of ["firmware", "shots", "hubs", "beans"]) {
    app.delete(app.findCollectionByNameOrId(name));
  }
});
