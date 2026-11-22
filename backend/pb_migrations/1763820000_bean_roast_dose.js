/// <reference path="../pb_data/types.d.ts" />
// Beans: roast date and dose (grams in), for dial-in and bag analysis later.

migrate((app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.add(new DateField({ name: "roast_date" }));
  beans.fields.add(new NumberField({ name: "dose_g", min: 1, max: 40 }));
  app.save(beans);
}, (app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.removeByName("roast_date");
  beans.fields.removeByName("dose_g");
  app.save(beans);
});
