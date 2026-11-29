//! Serial console on the USB Serial/JTAG port for board-day tests
//! (`espflash monitor`, type a command and Enter). Lines go to the main loop.

use std::io::BufRead;
use std::sync::mpsc::Sender;

use esp_idf_svc::sys;

pub const HELP: &str = "\
commands:
  help                 this list
  status               hub state, links, battery
  scan                 I2C scan
  pmu                  battery voltage/percent, VBUS, charge state
  pmu regs             PMU rail switches and voltages
  touchlp <win> <freq>  touch controller low-power scan window (0-3) and interval (1-255), until its next reset
  powertest [awake]    bench: sleep (or awake) current steps for the PPK2 from the next power-on (firmware/src/powertest.rs)
  autooff <min>        automatic power off after <min> minutes asleep, 0 = never (stored; Settings offers 0/10/30/60)
  exio                 expander input port (clears its interrupt)
  bright <10-100>      display brightness in percent (not stored)
  theme <dark|light|auto>  appearance (not stored; shows on the ready screen or at the next wake)
  location <lat,lon>   where the hub is, for Auto (stored)
  imu-off | wom        IMU power down | arm wake on motion (needs the GPIO18 wire)
  sleep [motion]       deep sleep now (motion: also wake on GPIO18)
  sleep <s>            deep sleep, wake again after <s> seconds (bench wake tests)
  ble <on|off>         Bluetooth on or off from the next wake (stored; off for a bench board)
  updates <url>        update host or folder, e.g. https://host/hub/dev (stored, from the next wake)
  crash                bench: panic now (tests the crash log sent to the server after the restart)
  stack                stack never used: the UI thread (a theme switch rebuilds the UI: the peak),
                       then the other threads and ESP-IDF's tasks (diag::STACK_TASKS)
  boot                 wake cause, reset reason (4 = panic), uptime, autocycle counts
  autocycle <n|stop>   bench: sleep 3 s and wake by itself n times, counting panics (no USB needed)
  soak <days|report|stop>  bench: a day of coffee, 30 sessions a day like real use (swipes, shots,
                       settings and theme, hotspot), measuring RAM, stacks, wake time, warnings (soak.rs)
  off                  power off through the AXP2101
  sim shot <s> | sim flush   inject a shot (valve open for <s> seconds) or a 3 s flush
  sim stopper <0-4>    inject a ShotStopper status
  sim remote           as if a ShotStopper with a scale took remote starts (bench: try hold to start)
  uislow [n]           log the next n frames that take 25 ms or more (default 20)
  remote <shot|stop|flush|backflush|detergent>  as if held or tapped on the screen (real FF17 writes!)
  wifi                 Wi-Fi state
  queue                offline queue
  ble                  ShotStopper link
  clock                system time, RTC, hub wall clock
  sound <name>         EXPERIMENT: play a sound (sound ? lists them)
  vol <0-100>          EXPERIMENT: sound volume (stored), plays the done sound
  awake <on|off>       debug: the ready screen never sleeps on its own (stored)
  touches <n>          log the next n touch-downs and taps (controller coordinates)
  inval <n>            log the next n areas LVGL redraws (what changes when nothing should)
  drag <x> <y1> <y2> <steps>  a scripted finger drag, one sample per UI frame
                       (system center: drag 184 4 300 20; close: drag 184 300 4 20)
  swipe <x1> <x2> <y> <steps>  the same sideways (next bean: swipe 300 60 224 12)
  hang                 stop the main loop (test: hold PWR 6 s, the PMU restarts the board)
  ota                  partitions and update state";

/// Read lines from the console and forward them.
pub fn start(tx: Sender<String>) {
    // SAFETY: install the USB Serial/JTAG driver and route stdin through it
    // (without it, reads from the console do not block and return nothing).
    unsafe {
        let mut cfg = sys::usb_serial_jtag_driver_config_t { tx_buffer_size: 1024, rx_buffer_size: 256 };
        sys::usb_serial_jtag_driver_install(&mut cfg);
        sys::esp_vfs_usb_serial_jtag_use_driver();
    }
    std::thread::Builder::new()
        .name("console".into())
        .stack_size(6 * 1024)
        .spawn(move || {
            let _task = crate::diag::register_task("console");
            let stdin = std::io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let line = line.trim().to_owned();
                if !line.is_empty() && tx.send(line).is_err() {
                    return;
                }
            }
        })
        .expect("spawn console");
}
