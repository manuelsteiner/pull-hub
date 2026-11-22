/// <reference path="../pb_data/types.d.ts" />
// Roasters as their own collection; more about each bag; what the hub cannot
// measure about each shot (dose, grind, rating, note), filled in from the
// phone or PC. Field names follow Beanconqueror where they overlap.

migrate((app) => {
  const roasters = new Collection({
    type: "base",
    name: "roasters",
    fields: [
      { name: "name", type: "text", required: true, max: 80 },
      { name: "url", type: "url" },
      { name: "note", type: "text", max: 2000 },
      { name: "created", type: "autodate", onCreate: true, onUpdate: false },
      { name: "updated", type: "autodate", onCreate: true, onUpdate: true },
    ],
    indexes: ["CREATE UNIQUE INDEX idx_roasters_name ON roasters (name)"],
  });
  app.save(roasters);

  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.add(new RelationField({ name: "roaster", collectionId: roasters.id, maxSelect: 1, cascadeDelete: false }));
  // Bag size in grams, for "about 3 shots left".
  beans.fields.add(new NumberField({ name: "bag_g", onlyInt: true, min: 0, max: 5000 }));
  beans.fields.add(new TextField({ name: "note", max: 2000 }));
  beans.fields.add(new URLField({ name: "url" }));
  app.save(beans);

  const shots = app.findCollectionByNameOrId("shots");
  // Copied from the bean when the shot arrives; 0 = unknown.
  shots.fields.add(new NumberField({ name: "dose_g", min: 0, max: 40 }));
  // Grinder setting as marked on the dial (text: "2.5", "1 turn + 3").
  shots.fields.add(new TextField({ name: "grind", max: 40 }));
  // 0 = not rated yet, otherwise 0.5 to 5.
  shots.fields.add(new NumberField({ name: "rating", min: 0, max: 5 }));
  shots.fields.add(new TextField({ name: "note", max: 2000 }));
  app.save(shots);
}, (app) => {
  const shots = app.findCollectionByNameOrId("shots");
  for (const f of ["dose_g", "grind", "rating", "note"]) shots.fields.removeByName(f);
  app.save(shots);
  const beans = app.findCollectionByNameOrId("beans");
  for (const f of ["roaster", "bag_g", "note", "url"]) beans.fields.removeByName(f);
  app.save(beans);
  app.delete(app.findCollectionByNameOrId("roasters"));
});
