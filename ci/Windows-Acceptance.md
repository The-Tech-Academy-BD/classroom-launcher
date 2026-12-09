# Native Windows Classroom acceptance

Use an approved Windows 10 or 11 test PC and record its architecture, OS build, package hash and signature status. The release smoke check starts the native window without signing in. These hands-on checks cover the enrolled account, installed apps and coding workflow. Keep normal Windows protections enabled. If the preview is blocked, use the existing pilot launcher and report the exact warning.

## Startup and catalogue

1. Run `./Windows-Smoke.ps1 -Launcher ".\TTA Classroom.exe"` for a read-only, shared-mode native window check. It opens and closes only the test process. The check uses the signed-out shared-device view.
2. Open Classroom normally, click **What’s new**, and compare the displayed version to the package receipt. Disconnect briefly on the disposable profile, reopen and confirm a status message appears and app launch requires a verified library. Reconnect and press **Refresh library**.
3. Sign in using an authorized disposable enrolled staff or student account. Confirm the correct role and granted project list. In the private-PC test, choose Remember, close, then reopen and check restoration without another Google prompt. In a separate window launched with `--shared`, verify that the saved approval isn’t used and the Remember control stays hidden. Use the launcher’s Sign out control before switching accounts.
4. On a supervised catalogue fixture, hide a test entry while the library is open. Refresh or attempt to open it. Verify it is unavailable. With an approved disposable account, revoke its device approval and confirm an app action requests new access. Use existing test authority for these changes.

Using an isolated catalogue, have its owner add a seventh title. Confirm that both a student and a staff account see it in TTA Store. Start with a fresh personal Library, add an installed app, then switch accounts and confirm the second seat has its own Library. Only the catalogue owner should be able to rename, hide or remove the seventh title.

## Installed apps and setup

Use an authorized installed copy of each app. Verify the path shown on the **Open** confirmation. Try a trusted default install and a machine where the app appears only via App Paths or an absolute PATH directory. Cancel the selection dialog once. Test a harmless wrong executable posing as OpenCode and confirm it can’t launch. Use disposable folders and keep existing application settings intact.

**Install** uses a supported exact WinGet package first. On an availability failure, test the verified publisher installer for OpenCode, Visual Studio Code or Blender on x64 or ARM64, or Arduino IDE on x64. Check that cancelling or a Windows security rejection ends the attempt. For titles with no verified installer for the device, including Processing, Godot and custom entries, use the official publisher page. Confirm the app is detected before adding it to the personal Library.

## Coding and staged files

1. For each enrolled role choose a disposable *local folder* and its approved project. Select **OpenCode → Coding workspace…**. Verify stock Desktop 2.4.5 or 2.4.6 opens the normal project and reads or changes only this checkout. Use a small original app. Request an edit and see the actual file change. Confirm the model and runner recorded by OpenCode.
2. Reopen the same private profile, role, and project. Confirm the previous local chat appears and any saved folder can be recalled. Use only approved test profiles for continuity.
3. Check the project without staging. Choose **Stage selected folder**, inspect the paths, and cancel once. Confirm no revision changes. Stage only the disposable project when authorized. Verify the resulting revision in the approved pilot workspace.
4. Confirm the model picker offers only private Qwen or server-authorized hosted routes for that project. Cancel hosted consent once. Any hosted smoke request needs an eligible tester and spend authorization. A supplied result should record whether its check was a static source/JSON check or a real project test. Use **Open pilot workspace** and sign in normally for authorized private preview or publication controls. The first native preview does not provide a general language test runner or an embedded publication preview. Keep those results separate from native window and coding-bridge acceptance.
