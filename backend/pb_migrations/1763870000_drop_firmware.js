/// <reference path="../pb_data/types.d.ts" />
// Firmware updates come from the update host (docs/updates.md), so the
// `firmware` collection and its files go. `hubs.firmware` (the version a hub
// reports) stays.

migrate((app) => {
  app.delete(app.findCollectionByNameOrId("firmware"));
}, (app) => {
  const autodates = [
    { name: "created", type: "autodate", onCreate: true, onUpdate: false },
    { name: "updated", type: "autodate", onCreate: true, onUpdate: true },
  ];
  app.save(new Collection({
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
  }));
});
