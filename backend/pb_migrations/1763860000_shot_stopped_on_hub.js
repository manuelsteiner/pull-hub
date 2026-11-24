/// <reference path="../pb_data/types.d.ts" />
// A shot started from the hub can be stopped there ("Hold to stop"): the hub
// sends stopped_by "hub" for those.

migrate((app) => {
  const shots = app.findCollectionByNameOrId("shots");
  shots.fields.getByName("stopped_by").values = ["stopper", "paddle", "hub"];
  app.save(shots);
}, (app) => {
  const shots = app.findCollectionByNameOrId("shots");
  shots.fields.getByName("stopped_by").values = ["stopper", "paddle"];
  app.save(shots);
});
