# Backend (PocketBase)

**A local stand-in, not the hubs' server.** Since 2026-11-28 both hubs use pull-web
(`~/Projects/pull-web`: production :8091, staging :8092), data and updates. This
PocketBase version of the same hub API (`docs/hub-api.md`) stays for tests without
pull-web; its data is test data only.

PocketBase 0.40.6 in the Incus container `pull-pb`, with the hub API as JS
hooks. Contract: `docs/hub-api.md`.

| Host | Container |
|---|---|
| `~/Projects/pull-hub/backend` | `/srv/pull/app` (`pb_migrations`, `pb_hooks`, `tests`) |
| `~/.local/share/pull-pocketbase` | `/srv/pull/pb_data` (database and files) |

Service: `systemctl status pocketbase` in the container, `0.0.0.0:8090`
(from the host: `http://<pull-pb IP>:8090`, `incus list pull-pb`). Hooks
reload on change; new migrations apply on restart.

## First steps

```sh
incus exec pull-pb -- sudo -u pb pocketbase superuser upsert you@example.com 'a-long-password' --dir /srv/pull/pb_data
incus exec pull-pb -- sudo -u pb pocketbase hub-add kitchen 3600 --dir /srv/pull/pb_data \
    --migrationsDir /srv/pull/app/pb_migrations --hooksDir /srv/pull/app/pb_hooks
```

Time zone with summer time (Central Europe here):

```sh
incus exec pull-pb -- sudo -u pb pocketbase hub-tz kitchen "CET-1CEST,M3.5.0,M10.5.0/3" --dir /srv/pull/pb_data \
    --migrationsDir /srv/pull/app/pb_migrations --hooksDir /srv/pull/app/pb_hooks
```

The second command prints the hub token once; it goes into the firmware's
git-ignored `secrets.rs` (milestone 7). Admin UI: `http://<pull-pb IP>:8090/_/`.
Shots with their weight curves: `http://<pull-pb IP>:8090/pull/shots` (plain page, no login;
`pb_hooks/curves.pb.js`).

Beans can also be added from the shell (dose in grams in, roast date optional):

```sh
incus exec pull-pb -- sudo -u pb pocketbase bean-add "Forever" "Peru & Guatemala, blend" 36 18 2026-11-16 \
    --dir /srv/pull/pb_data --migrationsDir /srv/pull/app/pb_migrations --hooksDir /srv/pull/app/pb_hooks
```

## Data

| Collection | Fields |
|---|---|
| `roasters` | `name` (unique), `url`, `note` |
| `beans` | `name`, `origin` (the hub's second line), `roaster`, `target_g` (grams out), `dose_g` (grams in), `roast_date`, `bag_g`, `url`, `note`, `images` (up to 10 JPEG/PNG/WebP, the first is the cover; thumbs `400x400`, `800x0`), `hub_image` (one bag cutout with a transparent PNG background, for the hub's ready screen), `archived` |
| `shots` | from the hub: `hub`, `bean`, `started_at`, `duration_ds`, `yield_dg`, `target_g`, `stopped_by`; filled in later: `dose_g`, `grind`, `rating` (0 = not rated, up to 5), `note` |
| `hubs` | see `docs/hub-api.md`; `firmware` is the version the hub last reported. Firmware updates come from the update host (`docs/updates.md`), not from here. |

The hub only receives a bean's name, origin and target. When a shot arrives
(or the hub corrects its bean), the server copies the bean's `dose_g` and the
`grind` of the last shot with that bean, so a grind setting carries over until
it is changed. A new bag (a new bean record, as in Beanconqueror's "Repeat")
starts from the last grind of an earlier bag with the same name and roaster. Field names follow Beanconqueror where they overlap, for a later
import or export.

## Tests

```sh
incus exec pull-pb -- python3 /srv/pull/app/tests/test_hub_api.py -v
```

Each run starts its own PocketBase on a free port with a temporary data dir.

## Rebuild the container

```sh
incus launch images:debian/13 pull-pb
incus config device add pull-pb app disk source=$HOME/Projects/pull-hub/backend path=/srv/pull/app shift=true
incus config device add pull-pb data disk source=$HOME/.local/share/pull-pocketbase path=/srv/pull/pb_data shift=true
incus exec pull-pb -- sh -c 'apt-get update && apt-get install -y unzip curl ca-certificates python3 sudo'
incus exec pull-pb -- sh -c 'cd /tmp && V=0.40.6 &&
  curl -sSLO https://github.com/pocketbase/pocketbase/releases/download/v$V/pocketbase_${V}_linux_amd64.zip &&
  curl -sSLO https://github.com/pocketbase/pocketbase/releases/download/v$V/checksums.txt &&
  grep linux_amd64.zip checksums.txt | sha256sum -c - && unzip -qo pocketbase_${V}_linux_amd64.zip pocketbase -d /usr/local/bin'
incus exec pull-pb -- useradd -u 1000 -M -d /srv/pull -s /usr/sbin/nologin pb
incus file push backend/pocketbase.service pull-pb/etc/systemd/system/pocketbase.service
incus exec pull-pb -- systemctl enable --now pocketbase
```

The board reaches the server over Wi-Fi, so it needs a LAN-reachable address
(an Incus `proxy` device on the host, or a bridged NIC). That is set up with
milestone 7.
