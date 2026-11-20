/// <reference path="../pb_data/types.d.ts" />
// `pocketbase hub-add <name> [tz_offset_s]`: register a hub and print its token
// (shown once; only its sha256 is stored). Copy the token into the hub's secrets.rs.
$app.rootCmd.addCommand(new Command({
  use: "hub-add",
  short: "Register a PULL hub and print its API token",
  run: (cmd, args) => {
    if (args.length < 1) throw new Error("usage: hub-add <name> [tz_offset_s]");
    const token = $security.randomString(40);
    const rec = new Record($app.findCollectionByNameOrId("hubs"));
    rec.set("name", args[0]);
    rec.set("token_hash", $security.sha256(token));
    rec.set("tz_offset_s", parseInt(args[1] || "0", 10));
    $app.save(rec);
    cmd.println(`hub ${rec.id} "${args[0]}" token: ${token}`);
  },
}));
