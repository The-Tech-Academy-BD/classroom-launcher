# TTA Classroom native preview

TTA Classroom opens approved installed apps and enrolled coding workspaces in a native Windows or macOS app. An enrolled Google account is required for classroom access.

Download a ZIP for your device from the [official releases page](https://github.com/The-Tech-Academy-BD/classroom-launcher/releases). Check it against that release's `SHA256SUMS.txt`, extract the archive and follow the included setup notes. Choose Windows x64 for Intel or AMD, Windows ARM64 for Windows on Arm, or universal macOS for Apple silicon and Intel. Install supported [OpenCode Desktop](https://opencode.ai/download) separately for coding. See [preview setup and testing](PRIVATE-TEST.md) for device sign-in, local projects, explicit staging and feedback.

These GitHub preview packages use unsigned Windows executables and an ad-hoc-signed macOS app without Apple notarization. Keep OS protections enabled and use an existing working launcher if your OS blocks the preview.

## Using the app library

Sign in with your enrolled Google account. Search by app name or purpose. Students see the selection their teacher saved for their account once the school enables assignments. Open an installed app from its library entry. When the school has verified a newer release for your operating system, **Update** appears separately. An unknown version leaves the installed app available.

For the TTA coding connection, select **OpenCode → Coding workspace…**, then choose your approved workspace and local project folder. Plain **Open** starts the installed editor.

## Build and test from source

Use the locked Cargo dependencies and Rust 1.95. On macOS, install the Apple command-line build tools. On Windows, install the Visual Studio C++ Build Tools with the Windows SDK and matching target architecture.

```sh
cargo test --locked
cargo build --release --locked
```

The release workflow compiles the x64 and ARM64 Windows MSVC targets with a static C runtime and combines the macOS arm64 and x86_64 slices into one app. Standard tests use synthetic records. The ignored browser, OpenCode and HTTPS tests require separately installed clients or live network access.

## Publish a preview

On the default branch, update the version in `Cargo.toml` and `Cargo.lock` and add the matching notes under `.github/release-notes/`. Select **Actions**, open the release workflow, and choose **Run workflow** from `main`. The workflow derives the `vX.Y.Z` tag from Cargo and tags the exact tested commit. Alternatively, push the matching version tag on a reviewed commit. The workflow builds and checks all platform archives, uploads them with checksums to a draft, and publishes the completed prerelease. If a draft is left behind, review it before retrying. Published versions are immutable in this workflow.

The source includes production code, synthetic fixtures and dependency notices. Dependencies retain their respective licenses.
