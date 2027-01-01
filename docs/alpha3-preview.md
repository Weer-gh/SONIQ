# Android engine Preview: release and hardware checks

Stable `studio.pureblack` and macOS are not release targets here. The Preview is `studio.pureblack.enginepreview`. `1.16-alpha3` is version code 36. Previously published previews used ephemeral CI debug certificates: Android may require uninstalling **only SONIQ Preview** once (this clears its app-private settings). Never uninstall the stable app. Starting with alpha3, keep the same Preview certificate and increase versionCode on every release. This is a separate key from any production signing identity.

## Provision the Preview identity once (repository owner)

In a private directory on a trusted machine, run the following in `bash` with `gh` already signed into the owner account. Do not paste passwords, base64, or keys into chat/logs or the repository. First check `gh secret list -R Weer-gh/SONIQ` and `gh variable list -R Weer-gh/SONIQ`: **if any of the three named settings already exist, do not rotate/overwrite them**. Reuse the backed-up originals or stop to recover an incomplete provisioning. Store the keystore and passphrase in separate protected backups before publishing. The commands fail rather than replace an existing local directory. Run without shell tracing.

```bash
set -eu
set +x
umask 077
repo=Weer-gh/SONIQ
existing_secrets=$(gh secret list -R "$repo" --json name --jq '.[].name'); existing_vars=$(gh variable list -R "$repo" --json name --jq '.[].name')
if printf '%s\n' "$existing_secrets" "$existing_vars" | grep -Eq '^SONIQ_PREVIEW_(P12_B64|PASSWORD|CERT_SHA256)$'; then
  echo 'Preview identity settings already exist; do not generate or replace them.' >&2; exit 1
fi
dir="$HOME/.soniq-preview-signing"; mkdir -m 700 "$dir"; cd "$dir"
openssl rand -hex 32 > password
openssl req -new -x509 -newkey rsa:3072 -sha256 -days 10000 \
  -subj '/CN=SONIQ Android Preview/' -passout file:password \
  -keyout generated.pem -out cert.pem
openssl pkcs12 -export -name soniq-preview -inkey generated.pem \
  -in cert.pem -passin fd:3 -passout file:password -out preview.p12 3<password
# Only the encrypted PKCS12 is needed for signing.
rm generated.pem
fingerprint=$(openssl x509 -in cert.pem -outform DER | openssl dgst -sha256 | awk '{print tolower($NF)}')
test "${#fingerprint}" = 64
set -o pipefail
openssl base64 -A -in preview.p12 | gh secret set SONIQ_PREVIEW_P12_B64 -R "$repo"
# Do not include the newline produced by openssl rand.
tr -d '\r\n' < password | gh secret set SONIQ_PREVIEW_PASSWORD -R "$repo"
gh variable set SONIQ_PREVIEW_CERT_SHA256 -R "$repo" --body "$fingerprint"
```

A fork PR or ordinary local build uses a disposable debug certificate and **must not** be distributed as the signed Preview. Review the exact release commit first, then push a `v1.16-alpha*` tag matching its debug versionName. On a tag push in the canonical repository only, a separate runner signs the APK and test APK without checking out or executing any project scripts. It compares both signer digests against the pin and fails closed if credentials/pin are absent. Wait for **all** checks including Android instrumentation to pass. Publish only the signed `SONIQ-1.16-alpha3-preview.apk` and the matching `soniq-corresponding-source.tar.gz` from the same run's `soniq-engine-preview` artifact, not the debug artifact or test APK. Store their SHA-256 hashes with release notes. Do not move an already distributed tag.

## Acceptance on Xiaomi 15 + JA11 / Cadenza II

CI checks native ABIs, code, package and emulator integration. It cannot certify listening, DAC controls, or bit-perfect output. Use a short file you own or a generated sample. Start playback with headphones off your ears at mute/very low level. Do not raise volume to 100% just to test bit-perfect.

| Check | How to test | Pass condition |
|---|---|---|
| Reproduce crackle | Compare the same 16-bit/44.1 kHz passage on Oboe and USB Direct; try 24/96 separately. Save signal path and USB counters before and after each run. | No audible USB crackle; if it occurs, record timestamp, format, route, packet/clock errors. Zero render underruns alone is not a pass. |
| Buttons and slider | On actual USB output (forced and automatic), start at mute and use single presses, in-app/background/locked. Switch to Oboe and Bluetooth. | Small predictable changes near the old 1.4–1.6% linear gain; controls agree, mute persists; system volume behaves normally outside USB. |
| DAC hotplug | Grant USB access, deny on a separate attempt, unplug mid-track, replug same device and switch to another output. | Correct status, no unintended resume or loud phone speaker, no false active route, profile restored safely. |
| Gain and bit-perfect | Inspect actual source, sink, DSP, sample depth, gain control and applied attenuation. Test native rates and active software attenuation. | Actual routing and resampling shown; no bit-perfect claim while digital processing changes samples. Hardware volume must work or clearly fall back. |
| Long playback | Play 30 min screen off, switch sample rates and test gapless with two adjacent tracks, then toggle DSP. | No unwanted silence, clipping, crash, loudness jump or suspended controls; path labels follow the audible output. |
| Upgrade continuity | From alpha3 onward update a previous build signed with the same Preview cert and lower versionCode using `adb install -r`; keep stable app installed separately. | Upgrade succeeds and retains Preview data. Stable settings and music are unchanged. |
