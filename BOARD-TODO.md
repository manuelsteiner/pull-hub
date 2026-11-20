# Waiting for the board

Things deferred until the hardware arrives:

- [ ] Milestone 0: read the factory flash twice, compare SHA-256, write `backup/RESTORE.md` (ask before any flash write).
- [ ] Confirm `/dev/ttyACM0` appears in `pull-dev` via the `unix-hotplug` rule, also in download mode (BOOT held).
- [ ] I2C scan: confirm addresses (AXP2101 0x34, QMI8658 0x6B, PCF85063 0x51, ES8311 0x18, TCA9554 ~0x20, touch 0x38 or 0x15).
- [ ] Board revision (V1 SH8601/FT3168 vs V2 CO5300/CST820) and driver choice.
- [ ] First flash of the skeleton (`cargo run --release`): confirm the hello, both I2C scans, and the reported revision.
- [ ] Confirm espflash writes the IDF bootloader, our partition table, the app to `ota_0`, and a blank `otadata` (`espflash read-flash` of 0xF000..0x11000).
- [ ] Pin checks against the schematic table.
- [ ] Display: esp_lcd QSPI panel in `firmware/src/display.rs` flush (block until DMA done), 2 px rounder for CO5300/SH8601, DMA-capable draw buffer, check RGB565 byte order.
- [ ] Frame rate of the shot release phase and the carousel (UI decision gate, see `docs/ui-decision.md`).
- [ ] Touch: logging, then gestures (swipe, pull-down) into `UiEvent`.
- [ ] AXP2101 readings and charge limits.
- [ ] Deep sleep, EXT1 wake sources, sleep current with a USB meter.
- [ ] Reed switch on GPIO17 with the real solenoid: GPIO edge ISR -> timestamp queue -> `core::reed::ReedDetector`; confirm 100 Hz pulses and pick `close_gap_ms` (30 to 50 ms) from a scope/log; on wake by GPIO17 call `assume_open`.
- [ ] NimBLE client in firmware on top of `core::stopper::StopperClient`: active scan (the name is in the scan response), match service and characteristics by the last 16 bits of ArduinoBLE's 128-bit UUIDs, subscribe FF12-FF15 then read FF11/FF15/FF14/FF12 after every connect. Test against `tools/shotstopper-sim` first, then the real ShotStopper (it accepts two clients).
