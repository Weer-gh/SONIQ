# USB descriptor fixtures

These are device configuration descriptor values, reconstructed from first-hand
public `lsusb -v` records in the same little-endian descriptor order. Lengths
are the original wTotalLength; no serial, string, HID report, or host data is included.

- `yuki-uac2.bin` (343 bytes): aune YUKI USB DAC, VID/PID 2fc6:f0b0.
  High-speed asynchronous stereo; 16, 24-packed, 32-bit PCM; DSD alternate
  rejected. The clock rates in the test come from the same DAC's ALSA
  `stream0` output (not from the USB configuration, where UAC2 does not put them).
- `thinkpad-uac1.bin` (242 bytes): Lenovo ThinkPad USB-C Dock Gen2,
  VID/PID 17ef:a396. Capture and playback; playback Feature Unit advertises
  master mute, **not** master volume. The input feature is not used for output.
  Source of both: [YUKI/dock public descriptor record](https://gist.github.com/tesseraMonger/45b9a8cd0fcd5d8427b893875f1f9597).
- `cm108-capture.bin` (153 bytes): C-Media 0d8c:013c configured for capture
  only; must not be accepted as a playback DAC. [Device descriptor record](https://gist.github.com/matoken/457f5e5f0ecb35d7f252).

Additional artificial devices in tests cover a fixed 48 kHz stereo dongle,
absence of a Feature Unit, packet-size limits, invalid rates, truncated
descriptors and implicit feedback rejection. These tests are not physical DAC
acceptance, and the descriptors are not claimed to be from the owner's AB13X.

- `jbl-48-only.bin` (326 bytes): JBL Quantum 400 0ecb:2039,
  two independent UAC1 AudioControl functions. Playback is fixed stereo
  16-bit/48 kHz. [Original lsusb report](https://bbs.archlinux.org/viewtopic.php?id=259744).
