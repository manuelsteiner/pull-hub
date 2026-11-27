#!/usr/bin/env python3
"""Record the hub's current with a Nordic Power Profiler Kit II (source meter).

The PPK2 powers the hub from its VOUT/GND pins (5.0 V into the hub's USB-C
VBUS, no battery fitted) and samples the current at 100 kHz. This keeps
10 ms averages, writes them to a CSV and prints a summary: average, the sleep
floor, time and charge per state (asleep / awake), and a battery estimate.

Needs ppk2-api (pip install ppk2-api; in pull-dev: ~/.venvs/ppk2). The PPK2's
output is switched on only with --on and off again at the end (--keep-on to
leave the hub powered).

  record.py --on --seconds 300 --csv backup/power/sleep.csv
"""

import argparse
import csv
import sys
import time

from ppk2_api.ppk2_api import PPK2_API

BIN_S = 0.01  # one CSV row per 10 ms


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--mv", type=int, default=5000, help="output voltage in mV (default 5000, USB)")
    ap.add_argument("--seconds", type=float, default=60, help="how long to record")
    ap.add_argument("--csv", help="write 10 ms rows (t_s, mean_mA, max_mA) here")
    ap.add_argument("--on", action="store_true", help="switch the PPK2 output on (required to power the hub)")
    ap.add_argument("--keep-on", action="store_true", help="leave the output on at the end")
    ap.add_argument("--asleep-below-ma", type=float, help="bins below this count as asleep (default: 5x the floor)")
    ap.add_argument("--battery-mah", type=float, default=0, help="battery capacity for an estimate")
    a = ap.parse_args()
    if not a.on:
        sys.exit("refusing to power the hub without --on")

    devs = PPK2_API.list_devices()
    if not devs:
        sys.exit("no PPK2 found")
    ppk = PPK2_API(devs[0], timeout=1, write_timeout=1, exclusive=True)
    ppk.get_modifiers()
    ppk.use_source_meter()
    ppk.set_source_voltage(a.mv)
    ppk.toggle_DUT_power("ON")
    ppk.start_measuring()

    bins = []  # (t_s, mean_mA, max_mA)
    acc, peak, t0 = [], 0.0, time.monotonic()
    next_bin = t0 + BIN_S
    try:
        while time.monotonic() - t0 < a.seconds:
            data = ppk.get_data()
            if data:
                samples, _ = ppk.get_samples(data)
                acc.extend(samples)
            now = time.monotonic()
            if now >= next_bin and acc:
                ma = [s / 1000 for s in acc]
                bins.append((round(now - t0, 3), sum(ma) / len(ma), max(ma)))
                acc, next_bin = [], next_bin + BIN_S
            time.sleep(0.002)
    except KeyboardInterrupt:
        pass
    finally:
        ppk.stop_measuring()
        if not a.keep_on:
            ppk.toggle_DUT_power("OFF")

    if not bins:
        sys.exit("no samples")
    if a.csv:
        with open(a.csv, "w", newline="") as f:
            w = csv.writer(f)
            w.writerow(["t_s", "mean_mA", "max_mA"])
            w.writerows(bins)

    means = sorted(b[1] for b in bins)
    span = bins[-1][0] - bins[0][0] + BIN_S
    avg = sum(b[1] for b in bins) / len(bins)
    floor = means[len(means) // 20]  # 5th percentile
    cut = a.asleep_below_ma or max(floor * 5, floor + 1)
    asleep = [b for b in bins if b[1] < cut]
    awake = [b for b in bins if b[1] >= cut]
    def mean(rows):
        return sum(r[1] for r in rows) / len(rows) if rows else 0.0
    print(f"{span:.1f} s at {a.mv} mV, {len(bins)} x 10 ms")
    print(f"average {avg:.2f} mA, peak {max(b[2] for b in bins):.0f} mA (10 ms max)")
    print(f"floor   {floor:.3f} mA (5th percentile of 10 ms means)")
    print(f"asleep  {len(asleep) * BIN_S:.1f} s at {mean(asleep):.3f} mA (below {cut:.2f} mA)")
    print(f"awake   {len(awake) * BIN_S:.1f} s at {mean(awake):.1f} mA")
    mah = avg * span / 3600
    print(f"charge  {mah:.3f} mAh in this recording at {a.mv} mV")
    if a.battery_mah:
        print(f"a {a.battery_mah:.0f} mAh battery at this average: {a.battery_mah / avg / 24:.1f} days "
              "(rough: the PMU's conversion from the battery differs from 5 V USB)")


if __name__ == "__main__":
    main()
