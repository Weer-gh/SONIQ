# SONIQ Engine · Android

An experimental native engine alongside SONIQ's existing Media3 path. This directory
is not a separate player, a macOS port or a claim of hardware certification.
**LegacyMedia3 is the initial default**. Do not change the default to Auto before M4.

## Build and verify

Requirements: Rust stable, JDK 17, Android SDK 35 / Build Tools 35.0.0, NDK
27.2.12479018, C/C++ toolchain, CMake and Ninja. From the repository root:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install --locked cargo-ndk --version 4.1.2
(cd engine && cargo test --workspace --locked)
export ANDROID_HOME=/absolute/path/to/Android/Sdk
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
bash engine/build-android.sh
./gradlew :app:testDebugUnitTest :app:assembleDebug
```

The script verifies both shared libraries, the exported C entry points and 16 KiB
ELF segment alignment before installing generated binaries under
`app/build/generated/soniq/jniLibs/{arm64-v8a,x86_64}/`. The output is a debug
APK at `app/build/outputs/apk/debug/app-debug.apk` (not a signed update to the
published release). The CI workflow only tests and packages debug artifacts; it
does not publish a release or need the author's signing key.

## Control plane, not the audio thread

The Rust `engine-api` crate is the definition of the portable types, commands,
errors and snapshots. Strings, vectors, JSON, file IO and FD duplication belong
on the control/decoder side. None belongs inside the audio callback.

* `EngineCommand` uses an internally tagged JSON object, e.g.
  `{"type":"Seek","position_ms":3200}`,
  `{"type":"SetOutputMode","mode":"UsbDirect"}`, or
  `{"type":"SetVolume","mode":"Software","value_linear":0.5}`.
* Native C bindings are declared in [include/soniq_engine.h](include/soniq_engine.h).
  A caller owns its opaque handle until destroy, and each returned string until
  `soniq_free_string`. Check for a null pointer before dereferencing it.
  Command success (NULL) means the command was admitted; decoder/route errors
  may appear later in the snapshot. Do not cast Kotlin/JVM objects to Rust pointers.
* A borrowed audio file FD is valid only for the synchronous JNI handoff; native
  code duplicates it before returning. Do not send an FD across a network or
  persist its integer value. In Kotlin, pass file offset and length as well for
  provider-backed entries. The owner of a UsbDeviceConnection retains it through
  attach and closes it only after native detach/stop has drained the device.
* `EngineSnapshot.contract_version = 1`. Null source, output, sink or hardware
  volume means unknown/not active, not zero. Device rates must come from the
  actual active device; an empty list means no capabilities were obtained.
  `last_error`, when present, has a stable machine code and diagnostic message.
  One snapshot may be shared by multiple UI fields; do not call JNI per row.
* `bit_perfect_status` is `{"status":"Active"}` or
  `{"status":"Inactive","reason":"FormatConverted"}` (other reasons in the API).
  It concerns the digital signal supplied to the sink, never the DAC's analogue
  circuit. Matching displayed rates is **not proof**: a system mixer, Bluetooth
  codec, software gain, PEQ, limiter, conversion, resampling, transitional fades
  or a route whose format is unverified must not produce an Active badge.
  Interleaved float32 carries all signed 16/24-bit integer values exactly with
  the correct power-of-two scaling, but not all signed 32-bit integers. A
  32-bit integer track converted through float32 is not claimed bit-perfect.
* Explicit UsbDirect failure must be visible. Auto may select a safe fallback;
  diagnostics describe the **actual** sink, not the user's requested mode.
  Neither default device rates nor a player setting documents DAC compatibility.
* The decoder and DSP prepare samples on a worker; sinks consume interleaved
  samples without blocking, allocating, invoking JVM, or logging per callback.
  Generations isolate samples from before and after seek or track replacement.

The checklist below is not a record of passed tests.

## M4 hardware acceptance gate

Keep the native engine opt-in until someone has recorded all rows on **two
distinct Android devices and two actual DAC models** (a 48 kHz-only dongle and
a UAC 2.0 unit covering 44.1–192 kHz). An emulator, descriptor fixtures and
a successful APK build cannot close this gate.

| Test | What to record |
| --- | --- |
| 30+ min gapless album, screen off | phone, Android/firmware, DAC, file formats, queue continuity, underrun deltas |
| 44.1 → 48 → 96 → 44.1 kHz on Oboe and USB Direct | requested mode, **actual** sink and rate, DSP flags, speed and clicks |
| Unplug/replug USB; attach/detach Bluetooth output | permission, route, pause or fallback, recovery and released USB handle |
| Incoming call, transient focus loss, spoken navigation | correct pause/duck/resume (no unwanted start) |
| Software, USB hardware and system volume, PEQ +6 dB | actual feature unit / fallback, preamp, clipping and audible transitions |

Test from SONIQ's playback UI. Use your own recordings or generated tones, start
quietly, and distinguish a manual observation from a hardware-verified transport
or a digital capture comparison.

## Distribution and third-party notices

The SONIQ engine is GPL-3.0-only. The Android APK also carries upstream license
texts/copyrights in `assets/soniq-engine-licenses/`. This includes the LGPL
libusb C library (not just the MIT Rust wrapper), original MPL-covered Symphonia
files, and both declarations shipped by the WavPack add-on. The build adds the
NDK/Rust runtime notices from its actual toolchains. After changing Cargo.lock,
run `python3 engine/tools/native_notices.py` from the checkout and review the diff.

When distributing a native APK, distribute its **matching corresponding source**
alongside it. In a clean, committed release checkout run
`bash engine/bundle-source.sh`; CI pairs the APK and the resulting source archive.
The bundle includes the Android sources, Cargo.lock, build scripts and the exact
native source dependencies. The asset `SOURCE-AND-RELINK.txt` describes how to
substitute a modified vendored libusb and relink it without SONIQ's signing key.

### Android preview alpha3: direct USB transport

The data queue is sized from the selected OUT endpoint interval: eight URBs,
about four milliseconds each for common full/high-speed intervals. Previously
a 125 µs high-speed endpoint had just four milliseconds queued *in total*.
We render one contiguous PCM block per URB, pack its variable-sized ISO
packets without padding, and count only completed media frames for USB
position/EOF. Explicit feedback still controls the fractional packet clock;
we do not guess a JA11 quirk or force conversion. The extra queue headroom
helps with scheduling stalls, but does not prove a specific DAC is crackle-free.

Volume keys/slider can update software gain on already buffered PCM without
seeking the decoder. A five-millisecond ramp runs at the actual output rate;
startup uses the selected attenuation immediately, before the attack envelope.
Clipping and preamp diagnostics describe processing upstream of this final
software gain. Hardware volume requires a supported, writable master control
and confirmation by GET_CUR no louder than the requested setting. Otherwise
software attenuation is used (including true mute). Reverting to software
does not deliberately raise the physical DAC to unity.

Additional snapshot fields (optional for older clients):
* `usb_diagnostics`: actual endpoint, alternate, slot/valid bits, service
  interval and queued nominal time; submitted frames (including idle silence),
  transfer errors, ISO packet errors/shorts, accepted/rejected explicit
  feedback, min/max accepted feedback in Hz, and largest observed time between
  data refills. These counters reset on opening a new stream. A large refill
  gap indicates scheduler pressure, not a counted device underrun by itself.
* `last_usb_fault`, `usb_paused`: An active USB detach or failed ISO transport
  parks the track at its completed position. Keep the specific reason and a
  final counter snapshot; do not automatically play out of the phone speaker.
  Reconnect alone is not consent to resume. A successful reopen can have
  fresh counters while the old fault is still inspectable.
* `android_device_id`, `applied_volume_linear`, `volume_fallback`: the
  actual positive device ID when reported by the Oboe stream, final target
  software scalar, and whether the requested hardware level required
  software fallback. The host cannot measure the analog listening level.
