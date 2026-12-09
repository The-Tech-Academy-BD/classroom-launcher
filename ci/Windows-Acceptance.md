# Native Windows Classroom acceptance

Use an approved Windows 10 or 11 test PC and record its architecture, OS build, package hash and signature status. The release smoke check starts the native window without signing in. These hands-on checks cover the enrolled account, installed apps and coding workflow. Keep normal Windows protections enabled. If the preview is blocked, use the existing pilot launcher and report the exact warning.

## Startup and catalogue

1. Run `./Windows-Smoke.ps1 -Launcher ".\TTA Classroom.exe"` for a read-only, shared-mode native window check. It opens and closes only the test process. The check uses the signed-out shared-device view.
2. Open Classroom normally, click **What’s new**, and compare the displayed version to the package receipt. Disconnect briefly on the disposable profile, reopen and confirm a status message appears and app launch requires a verified library. Reconnect and press **Refresh library**.
3. Sign in using an authorized disposable enrolled staff or student account. Confirm the correct role and granted project list. In the private-PC test, choose Remember, close, then reopen and check restoration without another Google prompt. In a separate window launched with `--shared`, verify that the saved approval isn’t used and the Remember control stays hidden. Use the launcher’s Sign out control before switching accounts.
4. On a supervised catalogue fixture, hide a test entry while the library is open. Refresh or attempt to open it. Verify it is unavailable. With an approved disposable account, revoke its device approval and confirm an app action requests new access. Use existing test authority for these changes.

For an assigned student test, search for a teacher-added seventh title, open its details, then switch to a different student. Check that the second account sees its own assignments. Revoke the first assignment, refresh, and confirm the title disappears.

## Installed apps and setup

Use an authorized installed copy of each app. Verify the path shown on the **Open** confirmation. Try a trusted default install and a machine where the app appears only via App Paths or an absolute PATH directory. Cancel the selection dialog once. Test a harmless wrong executable posing as OpenCode and confirm it can’t launch. Use disposable folders and keep existing application settings intact.

**Get app** offers the current exact WinGet catalog ID for Visual Studio Code, Blender, Arduino IDE and Godot. WinGet verifies the installer according to its catalog and your Windows settings. Processing uses its official publisher page. Custom entries open the vetted publisher page or ask for an already installed local executable. The OpenCode path first offers the pinned 2.4.6 WinGet entry, then an explicit architecture-specific official installer with a pinned hash and publisher signature check, followed by the official browser route. Early source review established that OpenCode’s WinGet availability can vary. Test this fallback without changing Windows security or any applicable device policy.

## Coding and staged files

1. For each enrolled role choose a disposable *local folder* and its approved project. Select **OpenCode → Coding workspace…**. Verify stock Desktop 2.4.5 or 2.4.6 opens the normal project and reads or changes only this checkout. Use a small original app. Request an edit and see the actual file change. Confirm the model and runner recorded by OpenCode.
2. Reopen the same private profile, role, and project. Confirm the previous local chat appears and any saved folder can be recalled. Use only approved test profiles for continuity.
3. Check the project without staging. Choose **Stage selected folder**, inspect the paths, and cancel once. Confirm no revision changes. Stage only the disposable project when authorized. Verify the resulting revision in the approved pilot workspace.
4. Confirm the model picker offers only private Qwen or server-authorized hosted routes for that project. Cancel hosted consent once. Any hosted smoke request needs an eligible tester and spend authorization. A supplied result should record whether its check was a static source/JSON check or a real project test. Use **Open pilot workspace** and sign in normally for authorized private preview or publication controls. The first native preview does not provide a general language test runner or an embedded publication preview. Keep those results separate from native window and coding-bridge acceptance.
