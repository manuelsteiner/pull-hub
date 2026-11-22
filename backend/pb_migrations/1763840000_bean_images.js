/// <reference path="../pb_data/types.d.ts" />
// Bean images (bag photos, info cards) for the web views; the first is the cover.
// Not sent to the hub.

migrate((app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.add(new FileField({
    name: "images",
    maxSelect: 10,
    maxSize: 10 * 1024 * 1024,
    mimeTypes: ["image/jpeg", "image/png", "image/webp"],
    thumbs: ["400x400", "800x0"],
  }));
  app.save(beans);
}, (app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.removeByName("images");
  app.save(beans);
});
