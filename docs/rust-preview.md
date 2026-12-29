# CodeRim Rust preview

**English** · [한국어](ko/rust-preview.md)

**[Download the macOS preview 2.1.41-rust.3](https://github.com/dlfkdLR/CodeRim/releases/tag/v2.1.41-rust.3)** · The [stable download and update channels](installation.md) stay on 2.1.41. Install this preview manually once when switching from the Swift app or a local build signed with the previous key.

## Install and update

Quit the previous CodeRim and retain your data and backups. On Mac, verify the download against `SHA256SUMS.txt` on the release page, then copy `CodeRim Preview.app` to Applications. The preview has its own app ID and data folder. The Windows archives are local build outputs and are excluded from this Mac release.

| System | Archive |
|---|---|
| macOS 14+ on Apple Silicon or Intel | `CodeRim-Preview-2.1.41-rust.3-macOS-universal.zip` |
| Windows x64 | `CodeRim-Rust-Windows-2.1.41-rust.3-x64-preview.zip` |
| Windows ARM64 | `CodeRim-Rust-Windows-2.1.41-rust.3-arm64-preview.zip` |

On Mac you can also install from the matching `.dmg`. The app uses an ad hoc signature and lacks a Developer ID signature and Apple notarization. macOS may block first launch. Keep system protections enabled. Windows signing and installation and Intel Mac execution still need verification.

On Mac, **General → Updates** offers **Check for updates automatically** and **Download and install automatically**. By default, CodeRim checks daily, downloads signed previews and installs them when you quit. macOS may ask for approval. Turn off automatic installation to be asked before downloading. Turn off automatic checks to use **Check for updates** on demand. Usage refresh settings are independent. A download icon in the menu bar signals a pending update prompt. Choose **View Available Update** to review it.

Mac checks the [dedicated Rust preview feed](https://raw.githubusercontent.com/dlfkdLR/CodeRim/update-feed/preview/appcast.xml) for higher build numbers. Sparkle verifies both the feed and the ZIP with the preview public key. Stable installations remain on their original channel.

### Previous CodeRim accounts and connection settings

1. In **General → Previous CodeRim accounts**, choose **Link saved Codex accounts** or **Link saved Claude Code accounts**. Allow access to that service’s Keychain item, review the account and workspace list and confirm.
2. Connect the service in **Providers** and open **Manage accounts**. CodeRim references the saved identity without copying login sessions. If the official tool is signed in to a different account, sign in to the matching one or add a verified profile folder. If Codex omits the account ID, the email and plan alone cannot verify a match. Claude Code may need status line integration and a new response.
3. For Ollama and other supported services, use **Providers → your service → Import previous connection**. Only approved settings are saved to new Keychain items. Existing configurations are skipped. Imported services stay paused until you resume them.

Keep the previous Keychain items. Removing a link in the Rust app leaves the source intact. Browser cookies, external login sessions and executable paths are excluded. Follow the separate steps below to migrate history.

Before manually moving, replacing or removing the preview, disconnect the Claude status line in Providers, turn off **General → Open at login** and choose **Diagnostics → Unlink CLI** on Mac if enabled. Choose **Quit CodeRim** from the menu or tray. Closing the window leaves the app running. Keep the data folder and previous build. Reconnect only the options you want.

## Find your way around on Mac

Open the menu bar icon and choose **Usage…** (⌘U) or **Settings…** (⌘,). Settings returns to the last pane. In **General**, set the language, refresh interval and start of week. You can set up Codex now or **Start without providers**.

In **Providers**, search by service name or ID. Open a result to review the connection options, then choose **Connect** when ready. Return to the list to select another service. For Codex and Claude Code, **Collect device usage** and **Check account limits** work independently. Turning off limit checks clears shared limits and stops limit alerts. **Disconnect monitoring** keeps the login and local history.

## Import or switch history

**Quit 2.1.41** before importing. Keep the original data and a backup. The preview reads the source without editing it. Activation briefly needs write access to lock SQLite while it rechecks the original.

- **Mac** — Open **General**, **Providers** with the search cleared, or **Diagnostics**. Choose **Import Swift history** for an empty preview, or **History migration and recovery** if you already have services or records. Select the folder containing `CodexMeter.sqlite` or `Claude.sqlite`. You can keep services connected.
- **Windows** — Before adding services to an empty preview, choose **Import 2.1.41 history** and enter the full path to the folder containing `usage.sqlite`.

Compare daily, weekly, monthly and lifetime totals. Check for missing logs, exclusions, uncertain duplicates and unsupported settings. A first import uses **Activate verified copies**. Provider order, mute, start of week and supported display settings can transfer. Set up integrations separately.

On Mac, compare both histories and the space required. **Keep current history** cancels the switch. **Activate verified copies and retain current history** saves the current history and makes the reviewed copy active. The app, CLI and widgets show only the active history. If data or settings change, compare again.

To go back, choose **Compare and restore retained history**. The preview preserves new activity on the side you leave. Monitoring, phone sharing and alerts pause on each switch. Review accounts, choose **Resume monitoring** for each service you want and enable sharing or alerts as needed. Switching leaves official logins, login items and CLI and widget registrations unchanged.

## Recovery and deletion

| Copy | What happens to it |
|---|---|
| Retained Mac history | Kept until you restore or delete it. **Delete this retained history** removes every service in that copy only. |
| Temporary recovery copy | When available, **Revert migration** deactivates an unchanged import. Diagnostics shows when the copy expires after seven days and lets you delete it sooner. |

**Clear local history** keeps source logs, excludes cleared events from future imports and clears that service in retained histories. A copy that cannot be cleared is blocked from restoration. Clearing local totals also discards temporary recovery copies. Check the scope before confirming.

If a switch, rollback or deletion is interrupted, reopen the preview. Check free space and write access if Diagnostics offers **Retry interrupted deletion**. Old values can remain in the CLI or widgets until publication and widget refresh succeed. If recovery still fails, keep the entire preview folder with its pending files. Use **Read-only recovery** to inspect totals when available, or quit and use the [desktop recovery commands](../rust/README.md#interrupted-rollback). `--recover` inspects history and `--recovery-copies` lists temporary copies. To return to 2.1.41, quit the preview first. Changes in the preview stay separate from the original database.

## Read the last snapshot

The CLI reads the last snapshot without contacting a service, even after you quit the app. The preview command is separate from the stable CLI.

| System | Preview folder | Snapshot inside it |
|---|---|---|
| Mac | `~/Library/Application Support/CodeRim Preview` | `Companion/snapshot.json` |
| Windows | `%LOCALAPPDATA%\CodeRim Preview` | `snapshot.json` |

**Mac** users can run these commands in Terminal. Replace the Applications path if the app is elsewhere.

```sh
"/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" doctor
"/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" tokens --provider codex --period today
"/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" usage --format json
```

**Windows** users can open PowerShell in the extracted folder.

```powershell
.\CodeRimCLI.exe doctor
.\CodeRimCLI.exe tokens --provider codex --period today
.\CodeRimCLI.exe usage --format json
```

You can also use `coderim-preview doctor` after installing the Mac link in Diagnostics with `~/.local/bin` on PATH, or registering the Windows preview alias.

On Mac, `usage` lists enabled services in your chosen order. `usage --provider all --format json` includes all 70 entries in a new preview snapshot. Requesting an unselected service by ID returns `disabled`. A service missing from an older file returns exit code 69.

In **Diagnostics**, compare the last usage event, **Source checked** and **CLI snapshot exported**. A successful scan counts even if the logs have not changed. Missing or unreadable sources and exporting again do not advance the check time. Mac local usage becomes stale after five minutes without a successful check. `doctor` shows the latest check and export times. If the date or time zone changed, refresh to recalculate today's totals.

## Connect a service

Search the [70-service setup guide](../website/preview-en.html#connections) by name or ID. `gemini` is Antigravity, `gemini-cli` is Gemini CLI, `opencode` is Go and `opencode-zen` is Zen. Keep credentials off the website. On Mac, **Edit connection** lets you review settings together. Changing the destination removes saved keys for that service.

On Mac, **Automatic** checks limits every minute while the notch is enabled and a session is running or compacting. The interval increases to five minutes while idle or when the notch is hidden. Local log monitoring and ChatGPT history follow their own schedules.

Azure OpenAI, Bedrock and Doubao checks may incur charges. Each needs separate approval. Automatic and bulk refreshes skip billable checks.

Saved credentials use the OS credential store. To use **Sign in with browser**, enter your own registered GitHub OAuth client ID for Copilot or Google desktop OAuth configuration for Antigravity and Gemini CLI. GitHub requests `read:user`. Google requests `cloud-platform`, which can allow access to your email and changes or deletion of Cloud data within your IAM permissions. Cancel if this is too broad. Review the [registration and scope details](../rust/crates/runtime/SIGNIN.md) before approving. Approval replaces the access token for that service. Sign in again when it expires. Leaving the screen cancels a pending sign-in. You can also enter a provider-issued token directly.

## Codex and Claude Code accounts

On Mac, go to **Providers → Codex or Claude Code → Manage accounts**. Resume monitoring first if paused. **Save default account** saves a reference to your current login. **Add signed-in profile** accepts an existing `CODEX_HOME` or `CLAUDE_CONFIG_DIR` folder. For another login, choose **Sign in with the official tool**, enter a full path for a new folder and complete sign-in within five minutes. Forgetting a profile leaves the tool's files and login in place.

| If CodeRim monitors A and you want to… | Choose this action for saved profile B |
|---|---|
| Inspect B's Codex limits | **View limits only** with account limit checks enabled. B appears only in this window. Monitoring and shared readings stay on A. |
| Start a session as B | **Open new CLI…** starts B in a separate terminal. Running sessions, monitoring and the default login stay as they were. |
| Monitor B | **Review switch** → **Verify and switch**. Check the identity and workspace and close active sessions when prompted. CodeRim clears old limits and account statistics, and keeps device history. The official default login stays unchanged. |
| Change the official tool's default login | **Switch default login…**. Save work, close CLI sessions and complete the official sign-in. If Codex is open, review **Quit Codex and switch**. Reopening requires identity verification. Claude Desktop has its own sign-in. |

If verification fails, check the official tool's login before resuming limit checks. On Windows, add an existing signed-in folder, switch the monitored profile and close active sessions before launching the CLI with that profile.

### Optional ChatGPT history

Codex can show separate server totals alongside device usage. On Mac, open **Usage → Overview → Include ChatGPT history** for setup. Once connected, turn history on or off directly from Overview. Enable **Read ChatGPT account history** and save an authorized account API token and account ID. On Mac, choose **5 min** or **15 min** under **Account history interval**. **General → Refresh interval → Manual** stops automatic checks. **Refresh account history** requests one update. Turning off account history clears in-memory totals. **Remove setting** erases saved inputs separately.

## Usage report files

In **Providers**, open the service's **Connection** settings. When **Quota file path** appears, choose the file on Mac or enter its full path on Windows. Use a provider-specific summary without credentials. Replace outdated exports and refresh. **Remove setting** clears the saved path.

| Provider | What to select |
|---|---|
| Cursor, Grok, GLM, Antigravity, Gemini CLI, Alibaba Token Plan, MiniMax, Kimi Code, Kiro, Augment, Amp, Xiaomi MiMo | That service's usage, billing or quota summary JSON |
| DeepSeek | Usage JSON and/or a separate JSON under **Cost report path** |
| Groq | Console usage summary JSON |
| Windsurf | Plan JSON or the installed app's `Windsurf/User/globalStorage/state.vscdb` plan cache |
| JetBrains AI | Leave the path empty for automatic detection or choose the IDE's `AIAssistantQuotaManager2.xml` |

DeepSeek and Groq can also make a live request if an API key is saved. Remove the key to use only local reports.

## iPhone sharing

Account names, projects and chat titles appear on the computer. You can choose separately whether to share titles with your iPhone.

Pairing sends the computer label, selected services, limits, daily totals and activity status to your chosen relay. Titles start off. Stop sharing and check for confirmation to remove this computer. Removing a phone leaves the relay account in place. Use a test relay for test data.

## Explore usage

On Mac, select Codex or Claude Code in **Usage**. Choose **Overview** (⌘1), **Usage analytics** (⌘2) or **Limits** (⌘3). Use `⌘[` to go back from a detail, and ⇧⌘1 or ⇧⌘2 to switch between connected services. If analytics is hidden, enable **Analytics** in the provider settings. These display options apply across services.

Select a period or chart bar to inspect the underlying models, projects and sessions. Choose 7 or 30 days to compare device tokens with messages, tool calls and skills for the monitored profile. Clear search and project filters to see the activity charts. Chats listed only in the index add no tokens.

API estimates use published model prices. Your subscription bill may differ. A model missing price data for part of a period still contributes tokens. Select a day with complete pricing to recalculate its cost. If files are unreadable, check the log location and access in Diagnostics before rebuilding. Earlier totals can remain visible while coverage is incomplete.

## Notch, alerts and diagnostics

- **Notch** visibility and notifications work independently. On Mac, configure expansion, banners and sound separately for task alerts. Completion and input requests can use different sounds. Local sounds work without banner permission. Importing Mac settings leaves task banners off.
- **Notify once when available** requires an exhausted limit and a verified identity. It works with Codex, Claude, Zed, Notion, IBM Bob and LiteLLM personal or team budgets. A fresh reading must confirm recovery on the same account. You can cancel one alert or clear all, including hidden limits.
- **Diagnostics** can record the last 128 timestamps, service IDs and result codes locally. Logging starts off. Turning it off keeps the existing file.

Four Mac widget kinds retain distinct selections. Live provider connections, installed widget upgrades, device cameras, lock screen and push delivery require separate checks. See [build instructions](../rust/README.md) and [verification status](../Documentation/RustRewrite/status.md) before relying on the preview.
