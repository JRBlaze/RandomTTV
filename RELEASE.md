# Releasing RandomTTV

The [release workflow](.github/workflows/release.yml) turns a stable version tag such as `v1.0.0` into one **draft** GitHub release. Windows, Linux and the two Mac builds run in parallel. Each job runs the frontend and Rust tests on its host before signing and staging the installers. A single dependent job assembles and checks the draft. Publishing is a separate decision.

| Platform | First install | In-app update |
| --- | --- | --- |
| Windows x64 | NSIS `-setup.exe` | Signed installer |
| macOS Apple silicon | `darwin-aarch64.dmg` | Signed `.app.tar.gz` |
| macOS Intel | `darwin-x86_64.dmg` | Signed `.app.tar.gz` |
| Linux x64 | `.AppImage` | Signed AppImage |

Keep the Linux AppImage in a writable directory and make it executable. On Linux, check the distribution’s WebKitGTK and GStreamer media support during playback testing.

## Set up the repository once

1. Use a public GitHub repository for anonymous update downloads. Enable Actions, permit release uploads and limit who can create `v*` tags. Tagged code runs with access to the signing credentials.
2. Keep the **same signing key** across versions. The public key in `src-tauri/updater.pub` is safe to commit. Back up the matching private key and password securely outside the project. Losing them prevents updates to existing installations. A fork preparing its own first release can create a new pair with `npx tauri signer generate -w "$HOME/.tauri/randomttv.key"` after `npm ci`. Copy only its `.pub` file to `src-tauri/updater.pub`. Never overwrite a key that is already in use.
3. Under **Settings → Secrets and variables → Actions**, create the repository secret `TAURI_SIGNING_PRIVATE_KEY` containing the private key **contents**. Add `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` for an encrypted key. GitHub supplies `GITHUB_TOKEN` automatically. Keep credentials out of repository variables, files and logs.
4. Decide on platform signing before distributing. The workflow signs Tauri updates. [Apple Developer ID signing and notarization](https://v2.tauri.app/distribute/sign/macos/) and [Windows Authenticode signing](https://v2.tauri.app/distribute/sign/windows/) require separate credentials and configuration. Without them, macOS may block opening the download and Windows may warn about the publisher. For macOS, configure the certificate, its password, the signing identity and a notarization method on the Mac runners only. For Windows, connect the certificate provider’s signing command to Tauri before bundling. Check native signatures on the final packages.

## Prepare a version

- Set the same stable `major.minor.patch` version in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `package.json`. Refresh and commit the corresponding lockfiles with the source. The workflow rejects a tag that disagrees with the Tauri version.
- Run `npm ci`, `npm run check` and `npm run build` on the reviewed revision. Run `cargo test --locked` inside each of `crates/discovery`, `crates/twitch` and `src-tauri`. Use `node --test tests/release.test.mjs` at the root for the release checks alone.
- Push the reviewed commit and tag it only when ready to build. For the first release, use `git tag -a v1.0.0 -m "RandomTTV 1.0.0"` and `git push origin v1.0.0`. Use a higher version for the next release.
- Check the workflow’s **draft** job. It checks ten files across four platforms, verifies the version in each signature, uploads the packages and compares GitHub’s SHA-256 digests. It uploads a single `latest.json` last with the final tag-based download URLs. Tauri verifies the package signature and signed version before installation.
- If the draft upload stops, rerun the failed job within seven days while the staged artifacts are available. A retry reuses matching files. Conflicting draft files require review. Published releases are protected from replacement.

## Test and publish

1. Inspect all four draft downloads on their target systems. Check launch, playback, saved preferences and the channel link. If a build fails, correct the problem and rerun the affected draft build before publishing. Leave previously published assets untouched.
2. Add release notes, check the platform labels and publish the draft as the latest stable release when approved. Check `https://github.com/OWNER/REPO/releases/latest/download/latest.json` while signed out, with the owner and repository from the build. The workflow injects that URL at build time. Drafts and prereleases do not become the public latest release.
3. Exercise the full update path with two successive versions built against the same repository and signing key. For a rehearsal before production, use a separate public test repository, its own signing key and disposable profiles. Launch the older build, check the notification, defer the install, then accept it. Confirm the new version and retained preferences. Windows exits when installation starts. Test a network failure and retry as well. The first release alone cannot establish this behavior.

The workflow follows the official [Tauri updater](https://v2.tauri.app/plugin/updater/) and [GitHub release assets](https://docs.github.com/en/rest/releases/assets) documentation.
