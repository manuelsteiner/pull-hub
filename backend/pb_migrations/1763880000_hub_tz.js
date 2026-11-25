/// <reference path="../pb_data/types.d.ts" />
// A hub's time zone as a POSIX TZ rule (summer time included), e.g.
// "CET-1CEST,M3.5.0,M10.5.0/3". The hub prefers it to tz_offset_s.

migrate((app) => {
  const hubs = app.findCollectionByNameOrId("hubs");
  hubs.fields.add(new TextField({ name: "tz", max: 64 }));
  app.save(hubs);
}, (app) => {
  const hubs = app.findCollectionByNameOrId("hubs");
  hubs.fields.removeByName("tz");
  app.save(hubs);
});
