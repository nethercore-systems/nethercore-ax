# Contributing to Nethercore AX

Unless you state otherwise, contributions you submit for inclusion are licensed under the same [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) terms, at the recipient’s choice.

Report bugs with the revision, platform, minimal reproduction and expected versus actual behavior. Report vulnerabilities [privately](SECURITY.md). Search existing issues before proposing a change. Discuss public APIs, machine limits, rollback or compatibility first. For a small agreed fix, link the issue in your PR and describe what you tested. See the [project workflow](AGENTS.md).

## Fresh checkout

Install Git, rustup, Python 3.14+ with standard-library Zstd for the independent ROM checks, CMake 3.16+ and C/C++ build tools (MSVC Build Tools on Windows or GCC and Make on Linux). Linux builds also need pkg-config and [ALSA development headers](https://docs.rs/crate/cpal/0.18.2) (`libasound2-dev` on Ubuntu). Offline tests need no sound device. Use Bash from the repository root. Rust, rustfmt and Clippy are pinned. Cargo builds Luau, Zstd and libopus from locked sources. Opus uses Ninja if available. The tracker player builds from the [pinned libxmp-lite archive](crates/ax-tracker/build.rs) in this checkout.

For local checkpoints, compile affected code, run focused regression and failure checks, inspect staged changes and respect hooks. Use `./tools/check.sh check` for formatting and Clippy or `./tools/check.sh test` for Rust and Python. Before pushing the exact candidate:

```sh
./tools/check.sh fmt
./tools/check.sh ci
```

Prefer a single package until a real boundary requires another. Commit the lockfile, keep CI permissions read-only, pin action revisions, and justify every new dependency, unsafe block, resource limit or nondeterministic API. Test rejection and recovery at trust boundaries. Put actual failures and reproduction commands in the ticket; do not commit build outputs, private traces or credentials.

## Publication and main CI

If no runner or step starts, inspect annotations, record run, SHA and external blocker. Do not change code, bypass or retry until recovery. Retry the current candidate once after recovery.

Before pushing, complete preflight and independent review on the pinned local head and base. Repeat both after repairs or drift. Publish one final PR per coherent batch with the reviewed base, head, tree, evidence and issue references. Only the coordinator records the required `AX local qualification` commit status on that exact head after verifying the remote head and unchanged base, passing fmt and ci logs and independent acceptance. Link the evidence and verify the status, issuer and SHA. It attests local qualification, not hosted success.

Require a PR, squash-only merging, strict up-to-date checks, resolved threads and applicable human approvals. Keep deletion and force-push protection with no bypasses. Recheck the base and head immediately before merge; requalify on drift. Verify the landed tree and parent.

Every push to `main` and manual dispatch runs Windows and Ubuntu checks, including distribution and cross-host trace comparison. PRs do not trigger them. Track each landed SHA and start the next local batch while checks run. Block the next ordinary merge until both hosts and `compare-traces` pass on the prior main SHA. Missing, cancelled or failed checks are not green. Prioritize regressions; only a locally qualified repair may land against a known regression. Preserve unrelated work. Require green exact-revision checks for milestones, releases and any criterion requiring hosted proof.

Ordinary tests cover four short redraw modes. Both hosts also run the [extended Pickup exercise](docs/core-vm.md#replay-pickup-on-both-hosts) every tenth **Check** run and on every manual **Check**. Run `./tools/check.sh cadence` locally for changes to tick scheduling, catch-up or the exercise itself, and when investigating pacing divergence. Link that result for review. Other changes can rely on the existing checks.

## Targeted checks

Use only the relevant [change evidence](docs/design-philosophy.md#change-specific-evidence), [distribution and widget checks](docs/console.md#check-the-distribution), [VM controls](docs/core-vm.md#check-game-lifecycle-and-isolation), [replay checks](docs/core-vm.md#replay-pickup-on-both-hosts) or [benchmarks](docs/core-vm.md#benchmarks-and-regressions).

For a pinned Luau package or conformance triage change, follow [pinned Luau conformance](docs/core-vm.md#check-pinned-luau-conformance-339): run the offline manifest/raw/ROM controls, then the prepared `tools/luau_conformance.py verify` and `scripts` checks and separate upstream `Luau.Conformance` target. Never copy or rewrite the upstream scripts into AX.

### Dev archives

The [distribution check](docs/console.md#check-the-distribution) tests the extracted archive on each host. Windows produces `ax-dev-windows-x86_64.zip` and `ax-console-windows-x86_64.zip`. Linux produces `ax-dev-linux-x86_64.tar.gz`. Both creator kits include [offline instructions](START.md), the native application pair, source examples and notices. Keep the checked bytes together. Rebuilding the same commit can change the pairing tag.

After native checks, Check verifies `target/report/apps.sha256` again and runs `python tools/console_check.py target/release --verify-archives target/dev`. On pushes to this repository's `main`, each successful host uploads its archives and `receipt.json` as `ax-dev-<matrix.os>-<run_id>-<run_attempt>` for two days. Use the matching Windows and Ubuntu artifacts from the same successful attempt and full revision only after `compare-traces` passes. This is a CI handoff. Check has read-only repository permissions and does not publish a release.

The separate [Dev publisher](.github/workflows/dev.yml) runs on GitHub-hosted Linux after a successful main push Check. Only its publishing job can write releases and attestations. It uses the trusted main workflow revision, checks the exact host jobs, comparison, handoffs and independent copy-floor application hashes, and never runs the downloads. A fresh draft holds the three tested archives. The publisher attests [the manifest](README.md#dev-downloads), attaches the bundle and rechecks the draft, current main and Check attempt before publishing a prerelease. Keep the existing playtest releases and previous builds.

If interrupted, check whether that exact publication already completed. Leave partial drafts private. Once the cause is resolved, rerun **Publish Dev** for the same eligible Check while the artifacts are available. Each publisher attempt uses a new tag. An expired or superseded handoff must wait for a new passing main push. Manual Check runs are ineligible. Exercise the offline controls with `python -m unittest discover -s tools -p test_dev.py`.

The [DevKit metadata check](docs/console.md#check-an-official-dev-build) uses pinned `ureq` with rustls for bounded anonymous HTTPS and `sigstore-verify` for offline bundle verification. Both use the existing AWS-LC provider. The verifier supplies the embedded production trust root. Update it through a reviewed dependency change with the lockfile and notices. Check the publisher identity against `dev.yml` and rerun the signed control before shipping a change. Put the example tag's original `dev.json` and `dev.jsonl` in a directory named by `AX_PUBLIC_CONTROL` and run `cargo test --locked --offline -p ax-core --bin ax-devkit builds:: -- --include-ignored`. The control uses simulated GitHub responses and reads only those two files.

For [staging](docs/console.md#stage-a-creator-kit-and-list-local-builds), `zip` reads Windows ZIP files and `tar` reads Linux tar streams. Both use `flate2` with its Rust backend. `tempfile` creates a fresh sibling directory for publication under a local install lock. Keep the reader aligned with `tools/kit_support.py` and each archive's own `SHA256SUMS`, including older kits with different notices. Reject files outside the producer's layout, links, duplicate names and mismatched execution modes.

The reader allows 30 seconds for metadata, up to 50 pages of 100 releases, 8 MiB per directory response and 256 KiB each for the manifest and bundle. It allows five minutes for one signed kit download, up to 256 MiB compressed, 512 MiB unpacked and 1,024 files. Check these safeguards against both actual host archives when the distribution grows. They do not change cartridge limits.

### Headless Linux

Use a fresh checkout on an Ubuntu 24.04 x86-64 VM with the build prerequisites above and standard CPython 3.14. Use a host without a display session or access to a physical GPU, audio device or controller. Leave the Vulkan loader variables unset. Run the release distribution once, as in the [Linux job](.github/workflows/check.yml). CPU traces and the Pulse and Cue offline mixes run before graphics setup.

Hosted runners can expose input devices. The Linux job runs both Python checks in transient systemd services with `PrivateDevices=yes`, using the runner’s user and group in the checkout. The host check still rejects an accessible joystick, display session or display socket. The commands below check the VM directly. Record its result separately from the isolated hosted run.

```sh
set -eo pipefail
cargo build --locked --release -p ax-core --bin ax-console --bin ax-devkit
mkdir target/headless
sha256sum target/release/ax-console target/release/ax-devkit > target/apps.sha256
AX_OFFLINE_REPORT=target/headless/offline.json AX_PICKUP_TRACE=pickup-races.trace python tools/console_check.py target/release
sudo apt-get update
sudo apt-get install -y --no-install-recommends libvulkan1 mesa-vulkan-drivers udev
echo 'Pillow==12.0.0 --hash=sha256:c98fa880d695de164b4135a52fd2e9cd7b7c90a9d8ac5e9e443a24a95ef9248e' |
  python -m pip install --require-hashes --only-binary=:all: --no-deps --target target/pillow -r /dev/stdin
PYTHONPATH="$PWD/target/pillow" python tools/direct_check.py --linux-headless target/headless
sha256sum -c target/apps.sha256
```

The check selects the native Mesa package's single Lavapipe manifest for both `VK_DRIVER_FILES` and `VK_ICD_FILENAMES`. Verify Vulkan, Cpu, llvmpipe and the Mesa version in `target/headless/report.json`. For driver errors, check those fields with `vulkaninfo` from `vulkan-tools` using the recorded manifest. Missing and incompatible manifests must each refuse capture with exit 6 while CPU gameplay still matches.

The `linux-headless-<sha>` artifact keeps these receipts for 60 days. Null entries have no verified result. On a Frames mismatch, `failure/` keeps the Console receipt and up to 2 MiB from the first failing tick. Successful raw captures are temporary. Record WSL component checks, clean VM results and hosted runs separately. Physical hardware, listening and human play require separate evidence.
