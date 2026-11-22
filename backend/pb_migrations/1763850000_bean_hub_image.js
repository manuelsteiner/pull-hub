/// <reference path="../pb_data/types.d.ts" />
// The bag as the hub shows it: a cutout with a transparent background (PNG or
// WebP). The hub gets it fitted into 132 x 112 px via /hub/beans/{id}/image.

migrate((app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.add(new FileField({
    name: "hub_image",
    maxSelect: 1,
    maxSize: 5 * 1024 * 1024,
    mimeTypes: ["image/png", "image/webp"],
    thumbs: ["132x112f"],
  }));
  app.save(beans);
}, (app) => {
  const beans = app.findCollectionByNameOrId("beans");
  beans.fields.removeByName("hub_image");
  app.save(beans);
});
