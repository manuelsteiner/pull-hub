"""Hub API tests against a throwaway PocketBase (stdlib only).

Run in the pull-pb container:
    python3 /srv/pull/app/tests/test_hub_api.py -v

Each run starts its own `pocketbase serve` on a free port with a fresh data
dir, the repo's migrations and hooks, a superuser and two hubs.
"""

import hashlib
import http.client
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import unittest
import uuid
import zlib
from pathlib import Path
from urllib import request
from urllib.error import HTTPError

APP = Path(__file__).resolve().parent.parent
PB = shutil.which("pocketbase") or "/usr/local/bin/pocketbase"
SU_EMAIL, SU_PASS = "test@pull.local", "test-password-123"


class Server:
    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="pull-pb-test-")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.base = f"http://127.0.0.1:{self.port}"

    def pb(self, *args) -> str:
        cmd = [PB, *args, "--dir", f"{self.dir}/data", "--migrationsDir", str(APP / "pb_migrations"), "--hooksDir", str(APP / "pb_hooks")]
        r = subprocess.run(cmd, check=True, capture_output=True, text=True)
        return r.stdout + r.stderr  # cobra's Println writes to stderr

    def start(self):
        self.pb("migrate", "up")
        self.pb("superuser", "upsert", SU_EMAIL, SU_PASS)
        self.hubs = {}
        for name, args in (("kitchen", ("3600", "CET-1CEST,M3.5.0,M10.5.0/3")), ("office", ("0",))):
            m = re.search(r"hub (\w+) .* token: (\S+)", self.pb("hub-add", name, *args))
            self.hubs[name] = {"id": m.group(1), "token": m.group(2)}
        self.pb("hub-tz", "office", "EST5EDT,M3.2.0,M11.1.0")
        cmd = [PB, "serve", "--http", f"127.0.0.1:{self.port}", "--dir", f"{self.dir}/data",
               "--migrationsDir", str(APP / "pb_migrations"), "--hooksDir", str(APP / "pb_hooks")]
        self.proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=open(os.environ.get("PB_TEST_LOG", os.devnull), "w"))
        for _ in range(100):
            try:
                request.urlopen(self.base + "/api/health", timeout=1)
                break
            except OSError:
                time.sleep(0.1)
        status, body = self.req("POST", "/api/collections/_superusers/auth-with-password",
                                body={"identity": SU_EMAIL, "password": SU_PASS})
        assert status == 200, body
        self.su = body["token"]

    def stop(self):
        self.proc.terminate()
        self.proc.wait(timeout=10)
        shutil.rmtree(self.dir, ignore_errors=True)

    def req(self, method, path, token=None, body=None, raw=None, headers=None, bearer=True):
        h = dict(headers or {})
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            h["Content-Type"] = "application/json"
        elif raw is not None:
            data = raw
        if token:
            h["Authorization"] = f"Bearer {token}" if bearer else token
        r = request.Request(self.base + path, data=data, method=method, headers=h)
        try:
            with request.urlopen(r, timeout=10) as resp:
                payload = resp.read()
                return resp.status, (json.loads(payload) if payload and resp.headers.get_content_type() == "application/json" else payload)
        except HTTPError as e:
            payload = e.read()
            return e.code, (json.loads(payload) if payload else None)

    # superuser helpers (the superuser token goes without "Bearer")
    def su_create(self, collection, body):
        status, rec = self.req("POST", f"/api/collections/{collection}/records", self.su, body, bearer=False)
        assert status == 200, rec
        return rec

    def su_update(self, collection, rid, body):
        status, rec = self.req("PATCH", f"/api/collections/{collection}/records/{rid}", self.su, body, bearer=False)
        assert status == 200, rec
        return rec

    def su_upload(self, collection, rid, field, filename, data, mime):
        """Multipart PATCH with one file (stdlib only)."""
        boundary = uuid.uuid4().hex
        body = (f"--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\n"
                f"Content-Type: {mime}\r\n\r\n").encode() + data + f"\r\n--{boundary}--\r\n".encode()
        status, rec = self.req("PATCH", f"/api/collections/{collection}/records/{rid}", self.su, raw=body,
                               headers={"Content-Type": f"multipart/form-data; boundary={boundary}"}, bearer=False)
        assert status == 200, rec
        return rec

    def su_get(self, collection, rid):
        return self.req("GET", f"/api/collections/{collection}/records/{rid}", self.su, bearer=False)[1]


S = Server()


def setUpModule():
    S.start()


def tearDownModule():
    S.stop()


def shot_id():
    """15 chars [a-z0-9], like core::queue::ShotId."""
    n, alphabet, out = uuid.uuid4().int, "abcdefghijklmnopqrstuvwxyz0123456789", ""
    for _ in range(15):
        n, r = divmod(n, 36)
        out += alphabet[r]
    return out


def png_rgba(w, h, rgba=(200, 120, 220, 255)):
    """A solid RGBA PNG (stdlib only)."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\x00" + bytes(rgba) * w for _ in range(h))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def png_size(data):
    assert data[:8] == b"\x89PNG\r\n\x1a\n", data[:16]
    return struct.unpack(">II", data[16:24])


def shot(**kw):
    s = {"id": shot_id(), "started_at": 1790000000, "duration_ds": 286, "yield_dg": None,
         "target_g": 36, "bean_id": None, "stopped_by": "stopper"}
    s.update(kw)
    return s


class Auth(unittest.TestCase):
    def test_routes_need_a_hub_token(self):
        for method, path in (("GET", "/hub/state"), ("POST", "/hub/shots"),
                             ("PATCH", "/hub/shots/abcdefghij12345"), ("GET", "/hub/events")):
            self.assertEqual(S.req(method, path)[0], 401, path)
            self.assertEqual(S.req(method, path, token="nope")[0], 401, path)

    def test_token_is_stored_hashed(self):
        # Only the sha256 is stored (superusers see hidden fields; others do not).
        hub = S.su_get("hubs", S.hubs["kitchen"]["id"])
        token = S.hubs["kitchen"]["token"]
        self.assertEqual(hub["token_hash"], hashlib.sha256(token.encode()).hexdigest())
        self.assertNotIn(token, json.dumps(hub))
        status, _ = S.req("GET", "/hub/state", token)
        self.assertEqual(status, 200)


class State(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.gatomboya = S.su_create("beans", {"name": "Gatomboya", "origin": "Kenya, washed", "target_g": 36})
        cls.santa = S.su_create("beans", {"name": "Santa Bárbara", "origin": "Colombia, washed", "target_g": 34})
        cls.old = S.su_create("beans", {"name": "Old bag", "origin": "", "target_g": 30, "archived": True})

    def state(self, hub="kitchen", headers=None):
        status, body = S.req("GET", "/hub/state", S.hubs[hub]["token"], headers=headers)
        self.assertEqual(status, 200, body)
        return body

    def test_beans_pick_and_time_zone(self):
        tok = S.hubs["kitchen"]["token"]
        S.req("POST", "/hub/shots", tok, shot(bean_id=self.santa["id"], started_at=1790000000))
        S.req("POST", "/hub/shots", tok, shot(bean_id=self.santa["id"], started_at=1790003600))
        S.su_update("hubs", S.hubs["kitchen"]["id"], {"pick_bean": self.gatomboya["id"], "pick_at": "2026-11-20 07:00:00.000Z"})
        st = self.state(headers={"X-Firmware-Version": "0.1.0"})
        self.assertEqual(st["tz_offset_s"], 3600)
        self.assertEqual(st["tz"], "CET-1CEST,M3.5.0,M10.5.0/3")
        self.assertEqual(self.state("office")["tz"], "EST5EDT,M3.2.0,M11.1.0")
        by_name = {b["name"]: b for b in st["beans"]}
        self.assertNotIn("Old bag", by_name)  # archived
        self.assertEqual(by_name["Santa Bárbara"]["last_pulled_at"], 1790003600)
        self.assertIsNone(by_name["Gatomboya"]["last_pulled_at"])
        self.assertEqual(by_name["Gatomboya"]["target_g"], 36)
        self.assertIsInstance(by_name["Gatomboya"]["added_at"], int)
        self.assertEqual(st["pick"], {"bean_id": self.gatomboya["id"], "at": 1795158000})
        self.assertLess(abs(st["server_time"] - time.time()), 5)
        hub = S.su_get("hubs", S.hubs["kitchen"]["id"])
        self.assertEqual(hub["firmware"], "0.1.0")
        self.assertTrue(hub["last_seen"])

    def test_version_changes_with_the_beans_only(self):
        v1 = self.state("office")["version"]
        self.assertEqual(self.state("office")["version"], v1)
        S.su_update("beans", self.gatomboya["id"], {"target_g": 37})
        self.assertNotEqual(self.state("office")["version"], v1)


class BagImages(unittest.TestCase):
    def test_state_links_the_image_and_the_route_fits_it(self):
        tok = S.hubs["office"]["token"]
        bean = S.su_create("beans", {"name": "Forever", "origin": "Peru & Guatemala, blend", "target_g": 36})
        plain = S.su_create("beans", {"name": "Plain", "origin": "", "target_g": 36})
        S.su_upload("beans", bean["id"], "hub_image", "forever_cut.png", png_rgba(400, 600), "image/png")
        status, st = S.req("GET", "/hub/state", tok)
        by_id = {b["id"]: b for b in st["beans"]}
        self.assertIsNone(by_id[plain["id"]]["image"])
        path = by_id[bean["id"]]["image"]
        self.assertTrue(path.startswith(f"/hub/beans/{bean['id']}/image?v=forever_cut"), path)
        status, data = S.req("GET", path, tok)
        self.assertEqual(status, 200)
        w, h = png_size(data)
        self.assertEqual((w <= 132, h), (True, 112))  # 400 x 600 fitted by height
        self.assertEqual(S.req("GET", path)[0], 401)
        self.assertEqual(S.req("GET", f"/hub/beans/{plain['id']}/image", tok)[0], 404)
        # A new upload changes the path, so the hub knows to fetch it again.
        S.su_upload("beans", bean["id"], "hub_image", "forever_cut.png", png_rgba(50, 50), "image/png")
        st2 = S.req("GET", "/hub/state", tok)[1]
        self.assertNotEqual({b["id"]: b for b in st2["beans"]}[bean["id"]]["image"], path)
        self.assertNotEqual(st2["version"], st["version"])


class Shots(unittest.TestCase):
    def setUp(self):
        self.tok = S.hubs["kitchen"]["token"]
        self.bean = S.su_create("beans", {"name": "Kigeyo", "origin": "Rwanda, washed", "target_g": 38})

    def test_create_is_idempotent_per_hub(self):
        s = shot(bean_id=self.bean["id"])
        self.assertEqual(S.req("POST", "/hub/shots", self.tok, s), (201, {"id": s["id"], "created": True, "bean_missing": False}))
        self.assertEqual(S.req("POST", "/hub/shots", self.tok, s), (200, {"id": s["id"], "created": False}))
        status, _ = S.req("POST", "/hub/shots", S.hubs["office"]["token"], s)
        self.assertEqual(status, 409)
        rec = S.su_get("shots", s["id"])
        self.assertEqual((rec["hub"], rec["bean"], rec["duration_ds"], rec["stopped_by"]), (S.hubs["kitchen"]["id"], self.bean["id"], 286, "stopper"))
        self.assertEqual(rec["started_at"], "2026-09-21 14:13:20.000Z")
        self.assertEqual(rec["yield_dg"], 0)  # unknown

    def test_unknown_bean_is_dropped_not_rejected(self):
        s = shot(bean_id="doesnotexist123")
        self.assertEqual(S.req("POST", "/hub/shots", self.tok, s)[1]["bean_missing"], True)
        self.assertEqual(S.su_get("shots", s["id"])["bean"], "")

    def test_a_shot_stopped_on_the_hub(self):
        s = shot(stopped_by="hub")
        self.assertEqual(S.req("POST", "/hub/shots", self.tok, s)[0], 201)
        self.assertEqual(S.su_get("shots", s["id"])["stopped_by"], "hub")

    def test_validation(self):
        bad = [shot(id="TOO-SHORT"), shot(stopped_by="hand"), shot(duration_ds=-1), shot(duration_ds=1.5),
               {k: v for k, v in shot().items() if k != "duration_ds"}, shot(bean_id=5)]
        for s in bad:
            self.assertEqual(S.req("POST", "/hub/shots", self.tok, s)[0], 400, s)

    def test_patch_bean_and_yield(self):
        s = shot()
        S.req("POST", "/hub/shots", self.tok, s)
        status, body = S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"bean_id": self.bean["id"]})
        self.assertEqual((status, body["bean_missing"]), (200, False))
        S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"yield_dg": 362})
        rec = S.su_get("shots", s["id"])
        self.assertEqual((rec["bean"], rec["yield_dg"]), (self.bean["id"], 362))
        S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"bean_id": None})
        self.assertEqual(S.su_get("shots", s["id"])["bean"], "")

    def test_dose_from_the_bean_grind_from_the_last_shot(self):
        roaster = S.su_create("roasters", {"name": f"Roaster {shot_id()}", "url": "https://example.com"})
        bean = S.su_create("beans", {"name": "Forever", "origin": "Peru & Guatemala, blend", "target_g": 36,
                                     "dose_g": 18.5, "roaster": roaster["id"], "bag_g": 500})
        first = shot(bean_id=bean["id"], started_at=1790000000)
        S.req("POST", "/hub/shots", self.tok, first)
        rec = S.su_get("shots", first["id"])
        self.assertEqual((rec["dose_g"], rec["grind"], rec["rating"]), (18.5, "", 0))
        # Set in the web UI after the first shot; the next shot carries it over.
        S.su_update("shots", first["id"], {"grind": "2.5", "rating": 4, "note": "a bit sour"})
        second = shot(bean_id=bean["id"], started_at=1790003600)
        S.req("POST", "/hub/shots", self.tok, second)
        self.assertEqual(S.su_get("shots", second["id"])["grind"], "2.5")
        # Another bean has its own grind history; a bean without dose gives 0.
        late = shot()
        S.req("POST", "/hub/shots", self.tok, late)
        S.req("PATCH", f"/hub/shots/{late['id']}", self.tok, {"bean_id": self.bean["id"]})
        rec = S.su_get("shots", late["id"])
        self.assertEqual((rec["dose_g"], rec["grind"]), (0, ""))
        # Correcting the bean takes that bean's defaults.
        S.req("PATCH", f"/hub/shots/{late['id']}", self.tok, {"bean_id": bean["id"]})
        rec = S.su_get("shots", late["id"])
        self.assertEqual((rec["dose_g"], rec["grind"]), (18.5, "2.5"))

    def test_a_new_bag_starts_from_the_last_grind_of_the_same_coffee(self):
        roaster = S.su_create("roasters", {"name": f"Roaster {shot_id()}"})
        other = S.su_create("roasters", {"name": f"Roaster {shot_id()}"})
        old_bag = S.su_create("beans", {"name": "Zarza Bloom", "origin": "Colombia", "target_g": 36, "roaster": roaster["id"]})
        s = shot(bean_id=old_bag["id"])
        S.req("POST", "/hub/shots", self.tok, s)
        S.su_update("shots", s["id"], {"grind": "1.8"})
        new_bag = S.su_create("beans", {"name": "Zarza Bloom", "origin": "Colombia", "target_g": 36, "roaster": roaster["id"]})
        same_name = S.su_create("beans", {"name": "Zarza Bloom", "origin": "Colombia", "target_g": 36, "roaster": other["id"]})
        first, stranger = shot(bean_id=new_bag["id"]), shot(bean_id=same_name["id"])
        S.req("POST", "/hub/shots", self.tok, first)
        S.req("POST", "/hub/shots", self.tok, stranger)
        self.assertEqual(S.su_get("shots", first["id"])["grind"], "1.8")
        self.assertEqual(S.su_get("shots", stranger["id"])["grind"], "")  # another roaster's coffee
        # Once the new bag has its own grind, that wins.
        S.su_update("shots", first["id"], {"grind": "2.0"})
        nxt = shot(bean_id=new_bag["id"], started_at=1790009000)
        S.req("POST", "/hub/shots", self.tok, nxt)
        self.assertEqual(S.su_get("shots", nxt["id"])["grind"], "2.0")

    def test_weight_curve_is_stored_and_shown(self):
        s = shot()
        S.req("POST", "/hub/shots", self.tok, s)
        samples = [[t, max(0, t - 40) * 2] for t in range(1, 280)]
        status, body = S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"samples": samples, "samples_total": 281})
        self.assertEqual(status, 200, body)
        self.assertFalse(body["samples_ignored"])
        # A repeat replaces it (the hub retries after a lost answer).
        S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"samples": samples, "samples_total": 281})
        status, page = S.req("GET", "/pull/shots")
        self.assertEqual(status, 200, page)
        self.assertIn(b"279 of 281 samples, 2 lost", page)
        self.assertEqual(page.count(b"279 of 281"), 1)
        self.assertIn(b"<polyline", page)
        self.assertNotIn(b"NaN", page)
        # w = 2 * (t - 40) dg: 1 g at t = 45, 2 g/s throughout.
        self.assertIn(b"First drops 4.5 s \xc2\xb7 mean 2.0 g/s \xc2\xb7 peak 2.0 g/s \xc2\xb7 end 2.0 g/s", page)

    def test_a_curve_on_the_post_and_a_short_total(self):
        s = shot(samples=[[0, 0], [10, 20]], samples_total=2)
        status, body = S.req("POST", "/hub/shots", self.tok, s)
        self.assertEqual((status, body["samples_ignored"]), (201, False))
        status, body = S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"samples": [[0, 0], [1, 0]], "samples_total": 1})
        self.assertEqual((status, body["samples_ignored"]), (200, True))
        status, body = S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"yield_dg": 360})
        self.assertNotIn("samples_ignored", body)

    def test_a_bad_curve_is_ignored_not_refused(self):
        s = shot()
        S.req("POST", "/hub/shots", self.tok, s)
        too_late = [[0, 0], [286 + 101, 0]]  # past duration_ds + 10 s
        for bad in ([], [[1, 0]], [[1, 2, 3], [2, 0]], [[5, 0], [4, 0]], [[1, "x"], [2, 0]], "nope", too_late,
                    [[1, 0], [2, 20001]]):
            status, body = S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"samples": bad})
            self.assertEqual(status, 200, bad)
            self.assertTrue(body["samples_ignored"], bad)

    def test_patch_is_limited_to_own_shots(self):
        s = shot()
        S.req("POST", "/hub/shots", self.tok, s)
        self.assertEqual(S.req("PATCH", f"/hub/shots/{s['id']}", S.hubs["office"]["token"], {"yield_dg": 1})[0], 404)
        self.assertEqual(S.req("PATCH", "/hub/shots/zzzzzzzzzzzzzzz", self.tok, {"yield_dg": 1})[0], 404)
        self.assertEqual(S.req("PATCH", f"/hub/shots/{s['id']}", self.tok, {"yield_dg": -3})[0], 400)


class Events(unittest.TestCase):
    def read_event(self, resp, deadline):
        buf = b""
        while time.time() < deadline:
            line = resp.fp.readline()
            if not line:
                break
            buf += line
            if buf.endswith(b"\n\n") and b"event: state" in buf:
                data = re.search(rb"data: (.*)\n", buf).group(1)
                return json.loads(data)["version"]
            if buf.endswith(b"\n\n"):
                buf = b""
        self.fail("no state event")

    def test_sse_reports_changes(self):
        conn = http.client.HTTPConnection("127.0.0.1", S.port, timeout=10)
        conn.request("GET", "/hub/events", headers={"Authorization": f"Bearer {S.hubs['office']['token']}"})
        resp = conn.getresponse()
        self.assertEqual(resp.status, 200)
        self.assertEqual(resp.getheader("Content-Type"), "text/event-stream")
        v1 = self.read_event(resp, time.time() + 5)
        S.su_create("beans", {"name": "Hartume", "origin": "Ethiopia, natural", "target_g": 40})
        t0 = time.time()
        v2 = self.read_event(resp, time.time() + 5)
        self.assertNotEqual(v1, v2)
        self.assertLess(time.time() - t0, 3)
        conn.close()


if __name__ == "__main__":
    unittest.main()
