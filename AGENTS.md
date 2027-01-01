# SONIQ Android development guidelines

- Preserve the existing Media3 engine and Room schema; change only the engine selector, integration and expanded signal diagnostics as needed. Keep LegacyMedia3 as the default until the hardware acceptance checklist in `engine/README.md` is complete.
- Put all new Rust code in `engine/`: `engine-api`, `decoder`, `ring-buffer`, `dsp`, `resampler`, and `soniq-engine-android`. Keep the portable API free of Android UI dependencies.
- Do not use `unwrap()` or `expect()` in audio callbacks or input-file handling. Return typed errors, and never allocate, lock, do I/O, log to disk or call JVM/Kotlin from a real-time audio callback.
- Include tests for each module/PR; run `cargo test --workspace` from `engine/` plus Android unit tests and the applicable build. Do not claim physical compatibility, bit-perfect output, or hardware acceptance without supporting evidence.
- Follow SONIQ's existing black/silver Compose design system and English/Russian localization. Android changes must not alter macOS code, existing music files or user data.
