# TTA Classroom native preview

TTA Classroom opens approved installed apps and enrolled coding workspaces in a native Windows or macOS app. An enrolled Google account is required for classroom access.

Download a ZIP for your device from the [official releases page](https://github.com/The-Tech-Academy-BD/classroom-launcher/releases). Check it against that release's `SHA256SUMS.txt`, extract the archive and follow the included setup notes. Choose Windows x64 for Intel or AMD, Windows ARM64 for Windows on Arm, or universal macOS for Apple silicon and Intel. Install supported [OpenCode Desktop](https://opencode.ai/download) separately for coding. See [preview setup and testing](PRIVATE-TEST.md) for device sign-in, local projects, explicit staging and feedback.

These GitHub preview packages use unsigned Windows executables and an ad-hoc-signed macOS app without Apple notarization. Keep OS protections enabled and use an existing working launcher if your OS blocks the preview.

## Using the app library

Sign in with your enrolled Google account and open **TTA Store**. Staff and students browse the same catalogue maintained by the school owner. Search by app name or purpose. Install a title or select its existing installation to add it to **My Library**. A new account starts with an empty Library. A remembered private-device account can reopen its saved apps. On a shared computer, sign out to clear the session. The Account panel shows the student’s name and ID when the school has supplied verified values.

**Open** starts an installed app. **Update** appears separately when Classroom can verify that a newer version exists for your operating system. An unknown version leaves the installed app available.

On Windows, **Install** first tries WinGet when the app has a supported package. If that package is unavailable, Classroom can verify a publisher installer for OpenCode, VS Code or Blender on x64 and ARM64, and Arduino IDE on x64. Other titles offer their approved publisher page. Cancelling or a Windows security block stops the attempt.

For the TTA coding connection, select **OpenCode → Coding workspace…**, then choose your approved workspace and local project folder. Plain **Open** starts the installed editor.

## Managing the school Store

Sign in to the pilot with the catalogue owner’s enrolled Google account. Choose **Manage classroom apps**, enter an app’s display name and its official HTTPS publisher page, then choose **Publish app**. Staff and students can refresh TTA Store to see the same enabled title. Use **Disable** to hide it or **Edit or remove** to change a custom title. Publishing a title does not install it on anyone’s computer. [Manage classroom apps](https://pilot.thetechacademy.net/ct183/access/owner/classroom/)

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
