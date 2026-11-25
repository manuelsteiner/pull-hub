/// <reference path="../pb_data/types.d.ts" />
// `pocketbase hub-add <name> [tz_offset_s] [tz]`: register a hub and print its token
// (shown once; only its sha256 is stored). Copy the token into the hub's secrets.rs.
// `tz` is a POSIX TZ rule with summer time, e.g. "CET-1CEST,M3.5.0,M10.5.0/3"
// (docs/hub-api.md); the hub prefers it to the fixed offset.
$app.rootCmd.addCommand(new Command({
  use: "hub-add",
  short: "Register a PULL hub and print its API token",
  run: (cmd, args) => {
    if (args.length < 1) throw new Error("usage: hub-add <name> [tz_offset_s] [tz]");
    const token = $security.randomString(40);
    const rec = new Record($app.findCollectionByNameOrId("hubs"));
    rec.set("name", args[0]);
    rec.set("token_hash", $security.sha256(token));
    rec.set("tz_offset_s", parseInt(args[1] || "0", 10));
    rec.set("tz", args[2] || "");
    $app.save(rec);
    cmd.println(`hub ${rec.id} "${args[0]}" token: ${token}`);
  },
}));

// `pocketbase hub-tz <name> <tz>`: set a hub's time zone rule ("" clears it).
$app.rootCmd.addCommand(new Command({
  use: "hub-tz",
  short: "Set a hub's POSIX TZ rule, e.g. CET-1CEST,M3.5.0,M10.5.0/3",
  run: (cmd, args) => {
    if (args.length < 2) throw new Error("usage: hub-tz <name> <tz>");
    const rec = $app.findFirstRecordByData("hubs", "name", args[0]);
    rec.set("tz", args[1]);
    $app.save(rec);
    cmd.println(`hub ${rec.id} "${args[0]}" tz: ${args[1] || "(none)"}`);
  },
}));

// `pocketbase bean-add <name> <origin> <target_g> [dose_g] [roast_date YYYY-MM-DD]`: add a bean.
$app.rootCmd.addCommand(new Command({
  use: "bean-add",
  short: "Add a bean (name, origin line, target grams out, dose grams in, roast date)",
  run: (cmd, args) => {
    if (args.length < 3) throw new Error("usage: bean-add <name> <origin> <target_g> [dose_g] [roast_date YYYY-MM-DD]");
    const rec = new Record($app.findCollectionByNameOrId("beans"));
    rec.set("name", args[0]);
    rec.set("origin", args[1]);
    rec.set("target_g", parseInt(args[2], 10));
    if (args[3]) rec.set("dose_g", parseFloat(args[3]));
    if (args[4]) {
      if (!/^\d{4}-\d{2}-\d{2}$/.test(args[4])) throw new Error("roast_date must be YYYY-MM-DD");
      rec.set("roast_date", `${args[4]} 00:00:00.000Z`);
    }
    $app.save(rec);
    cmd.println(`bean ${rec.id} "${args[0]}"`);
  },
}));
