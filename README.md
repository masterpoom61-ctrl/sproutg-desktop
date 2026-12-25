# SproutG 3.2.1

«Заготовка» в верхней панели открывает конструктор паков O1, заполнение по GEO и список ручного создания в Octo. Для модуля требуется SproutG.Web 3.2.1 с включённым сервисом Google Sheets. Обновите существующее развёртывание закрытым комплектом сервера. Настройки подключения сохраняются.

SproutG is a Windows x64 desktop client built with [Tauri 2 and Rust](src-tauri/README.md). Local HTML, CSS and JavaScript are embedded in SproutG.exe and displayed by the system WebView2 runtime. Rust manages windows, local data, the [durable write queue](v3/core/src/lib.rs) and GitHub updates. A separate Google session connects to the configured Apps Script deployment.

After an upgrade from Electron, sign back in to Google using the status button and re-save the 3DS text in Settings if used. The existing Apps Script address is imported on first launch.

## What Changed In v2.0.2

- Removed beta version suffixes and updated SproutG/SproutG.Web to `v2.0.2`.
- Moved Home next to Companies and removed the visible `Просмотр` version text from the main UI.
- Added themed statistics history, updated June 2026 point rules, stronger glass panels, split `+` status controls, SMSPool key settings, company duplicate checks and priority reads over queued saves.

## What Changed In v2.0.1-beta.1

- Added a Home icon button in the topbar to return to the O1/MCC start screen.
- Prevented the Company page from being saved as the next startup page.
- Added hover/active feedback for topbar icon buttons and window controls.
- Added themed gradient backgrounds for all desktop themes.
- Fixed app shutdown so the close button stops hidden bridge/windows and exits Electron instead of leaving duplicate processes in Task Manager.
- Added a SproutG.Web handoff summary for the Apps Script project.

## What Changed In v2.0.1-beta.0

- Fixed broken Russian glyphs in the local renderer and settings UI.
- Reworked the topbar into compact icon buttons for companies, statistics and settings.
- Changed the Google Sheets badge to compact Russian `Статус:` with a check mark or loading spinner.
- Improved Light Classic, Dark IOS and Light OldMoney contrast; Light OldMoney now uses a greener palette.
- Added theme-switch guards to prevent flicker when themes are changed quickly.
- Fixed the settings button so clicking it while the settings window is open closes the window instead of reopening it.
- Removed the obsolete embedded settings page from the main renderer.
- Synchronized desktop `SproutG` and Apps Script `SproutG.Web` versions.

## What Changed In v2.0.0-beta.1

- Russian topbar and Google Sheet connection status.
- `Компании` moved to the topbar; internal page switchers now keep only O1/MCC.
- Added four theme ids: Dark Classic, Light Classic, Dark IOS, Light OldMoney.
- Moved UI/bridge reload into Settings.
- Added visible sync/loading indicator for bridge requests.
- Startup update check is notification-only and runs at most once per Windows boot.
- Removed obsolete wrapper renderer files and old BrowserView helpers.

## What Changed In v2.0.0-beta.0

- Fixed Apps Script bridge transport for Web App iframe/subframe rendering.
- Replaced the hidden detached `BrowserView` bridge with a hidden `BrowserWindow`.
- Bridge API messages are now broadcast into nested frames, which fixes stuck O1/MCC searches when desktop waits forever for `BRIDGE_READY`.
- The topbar labels were cleaned up to avoid broken glyphs in the local shell.

## What Changed In v1.4.0

- The main window no longer loads the Apps Script `/exec` UI as the visible application.
- The O1/MCC/Settings/Company UI was ported from the legacy Apps Script interface into local renderer files.
- A hidden bridge webContents keeps using the same Electron session partition: `persist:sproutg`.
- Renderer calls main process through IPC; main talks to Apps Script through `API_CALL` / `API_BATCH` postMessage transport.
- Added request queueing until `BRIDGE_READY`, request timeouts, bridge reconnect, and read-operation retry.
- Preserved local settings, stats, points, status state, stored web URL, window bounds, Google session and GitHub auto-update.

## Development

Use Node.js 22 or newer and stable Rust with Cargo and rustfmt. GitHub builds use Windows x64 MSVC. No Rust toolchain is required on the user's computer.

```bash
npm ci
npm test
npm start
```

On a clean installation, enter the Apps Script Web App deployment URL or ID. A Windows WebView2 runtime is required.

## Windows Build

```bash
npm run dist:win -- --publish never
npm run check:update
node scripts/validate-release.js --dir dist --tag v3.2.1
```

## Release With GitHub Auto-Update

The [release workflow](.github/workflows/release.yml) is triggered by a stable version tag matching the package. It builds the native application and NSIS installer, simulates upgrades from 2.4.3 and 3.0.0 and verifies the installer, blockmap and `latest.yml` before publishing a GitHub Release as Latest. A push of the release tag starts publication. Keep the private Apps Script export and local user files outside the release.

## Compatibility Notes

- `appId` remains `com.sproutg.desktop`.
- `productName` remains `SproutG`.
- WebView2 uses a separate Google session. The old Electron profile remains on disk.
- NSIS keeps `deleteAppDataOnUninstall: false`.
- The new local store is in `%APPDATA%\SproutG\tauri-v1`.
