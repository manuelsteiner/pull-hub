/// <reference path="../pb_data/types.d.ts" />
// A shot's weight curve from the ShotStopper (FF1A), sent by the hub after the
// shot: samples [[t in 0.1 s, w in 0.1 g], ...] at about 10 Hz, and how many
// the ShotStopper produced (samples_total; the rest were lost over Bluetooth).
// Its own collection so the shot rows stay small.

migrate((app) => {
  const shots = app.findCollectionByNameOrId("shots");
  const curves = new Collection({
    type: "base",
    name: "shot_curves",
    fields: [
      { name: "shot", type: "relation", collectionId: shots.id, maxSelect: 1, required: true, cascadeDelete: true },
      { name: "samples", type: "json", maxSize: 200000 },
      { name: "n", type: "number", onlyInt: true, min: 0 },
      { name: "samples_total", type: "number", onlyInt: true, min: 0 },
      { name: "created", type: "autodate", onCreate: true, onUpdate: false },
      { name: "updated", type: "autodate", onCreate: true, onUpdate: true },
    ],
    indexes: ["CREATE UNIQUE INDEX idx_shot_curves_shot ON shot_curves (shot)"],
  });
  app.save(curves);
}, (app) => {
  app.delete(app.findCollectionByNameOrId("shot_curves"));
});
