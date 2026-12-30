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

On Mac, choose a mode under **General → App updates**. The default, **Auto-install**, checks daily, downloads signed previews and installs them when you quit. macOS may ask for approval. **Notify me** asks before downloading. **Manual** checks only when requested. Use **Check now** in any mode. Usage refresh settings are independent. When a download icon appears in the menu bar, choose **View Available Update** to review the prompt.

Mac checks the [dedicated Rust preview feed](https://raw.githubusercontent.com/dlfkdLR/CodeRim/update-feed/preview/appcast.xml) for higher build numbers. Sparkle verifies both the feed and the ZIP with the preview public key. Stable installations remain on their original channel.

Before manually moving, replacing or removing the preview, disconnect the Claude status line in Providers, turn off **General → Open at login** and choose **Diagnostics → Unlink CLI** on Mac if enabled. Choose **Quit CodeRim** from the menu or tray. Closing the window leaves the app running. Keep the data folder and previous build. Reconnect only the options you want.

## See usage on this Mac

In the current macOS source build, CodeRim detects Codex and Claude Code from the tool’s sign-in information or a nonempty local session log. With default settings, you can see device usage without adding a provider or saving a profile.

1. From the menu bar, open **Settings…** (⌘,) → **General**. Sign in or start a task in Codex or Claude Code. With the default settings, CodeRim detects new tools while the app stays open. Choose **Check again** for an immediate check.
2. Under **On this Mac**, choose **View usage** beside the tool. **Overview** shows that tool’s totals across accounts on this Mac. Session logs can contribute usage even when the sign-in is unverified.
3. If totals are missing, start a session and choose **Refresh All** (⌘R). In **General → Refresh interval → Manual**, use this command to read new logs. CodeRim still checks for tools at launch and wake, but skips periodic checks. Task monitoring and iPhone sharing have separate settings.

Automatic setup enables device usage only. Account limits and ChatGPT history stay off. CodeRim keeps your selected profile and respects disabled settings. **Accounts** shows the tool’s current sign-in separately from profiles you save in CodeRim.

- **Reconnect a tool.** Disconnected tools stay disconnected. In **General**, press ⌘F and search for `reconnect Codex` or `reconnect Claude`. Open the tool’s settings from the results and choose **Connect**. CodeRim keeps your previous choices for **Collect device usage** and **Check account limits**.
- **Choose which tools to detect.** Before connecting a tool, press ⌘F in **General** and search for `Codex setup` or `Claude setup`. Turn **Detect automatically on this Mac** on or off for that tool. Turning it back on checks for the tool immediately.
- **Connect manually.** In the new tool’s setup, choose **Use logs only** or **Include limits**. Adding it directly from **Add Provider…** enables device usage only.
- **If an iPhone is paired**, review the tool under **General → On this Mac** and choose one of those two options to connect. Readings for the options you enable can then be shared with the phone.

## Find settings and providers on Mac

In **General**, press ⌘F and search for `refresh` or `새로고침`. Search includes controls inside collapsed groups. Press Esc to clear it. To change the start of the week, open **Usage display → Start of week**.

In **Providers**, press ⌘F to search both added and available services, or choose **Add Provider…** to browse. Search by name or ID. Both `Claude Code` and `클로드 코드` work in either language. Enter API keys in the app only.

In **Providers**, open Codex or Claude Code to set **Collect device usage** and **Check account limits** independently. You can also turn on account checks in **Usage → Limits** (⌘3). Turning off limit checks clears shared limits and stops limit alerts.

If CodeRim can’t find the Codex CLI, expand **Codex CLI** in setup and select the executable or enter its absolute path. For an existing connection, open **Providers → Codex → Manage connection**.

To see Claude Code limits, open **Providers → Claude Code**, turn on **Check account limits** and choose **Connect status line**. On [supported plans](https://code.claude.com/docs/en/statusline#rate-limit-usage), limits appear after the first reply in a new Claude Code session. To replace or disconnect an existing configuration, open **Manage existing status line**. If limit checks are off, expand **Claude status line** first. Device history works without a status line connection.

Use **Providers → Edit** to reorder services or choose **Stop Monitoring**. Your login and device history stay in place. Detection leaves paused and disconnected services alone. Open a paused provider and choose **Resume monitoring**. To reconnect a removed provider, find it in **Providers** and choose **Connect**.

## Import or switch history

**Quit 2.1.41** before importing. Keep the original data and a backup. The preview reads the source without editing it. Activation briefly needs write access to lock SQLite while it rechecks the original.

- **Mac** — Open **Diagnostics**. Choose **Review Swift migration** for an empty preview, or **History migration and recovery** if you already have services or records. Select the folder containing `CodexMeter.sqlite` or `Claude.sqlite`. You can keep services connected. The preview does not restore accounts or credentials from the Swift app’s Keychain.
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

In **Diagnostics**, compare the last usage event, **Source checked** and **CLI snapshot exported**. A successful scan counts even if the logs have not changed. Missing or unreadable sources and exporting again do not advance the check time. Mac local usage becomes stale after five minutes without a successful check. `doctor` shows the latest check and export times. On Mac, CodeRim recalculates today's totals at midnight and on wake. After switching time zones, activate the app or refresh for an immediate update.

In **Diagnostics → Device history by provider** on Mac, choose a tool to reveal the first and latest events, log paths, rebuild and deletion controls. Read errors and interrupted deletions stay visible when collapsed.

If you see **Save pending**, check free space and write access, then choose **Diagnostics → Retry save**. This writes only the failed snapshot or alert state and preserves your choice about account limits. Wake and refresh also retry pending saves.

## Connect a service

Search the [70-service setup guide](../website/preview-en.html#connections) by name or ID. `gemini` is Antigravity, `gemini-cli` is Gemini CLI, `opencode` is Go and `opencode-zen` is Zen. Keep credentials off the website. On Mac, **Edit connection** lets you review settings together. Changing the destination removes saved keys for that service.

On Mac, **Automatic** checks limits every minute while the notch is enabled and a session is running or compacting. The interval increases to five minutes while idle or when the notch is hidden. Local log monitoring and ChatGPT history follow their own schedules.

Azure OpenAI, Bedrock and Doubao checks may incur charges. Each needs separate approval. Automatic and bulk refreshes skip billable checks.

Saved credentials use the OS credential store. To use **Sign in with browser**, enter your own registered GitHub OAuth client ID for Copilot or Google desktop OAuth configuration for Antigravity and Gemini CLI. GitHub requests `read:user`. Google requests `cloud-platform`, which can allow access to your email and changes or deletion of Cloud data within your IAM permissions. Cancel if this is too broad. Review the [registration and scope details](../rust/crates/runtime/SIGNIN.md) before approving. Approval replaces the access token for that service. Sign in again when it expires. Leaving the screen cancels a pending sign-in. You can also enter a provider-issued token directly.

## Codex and Claude Code accounts

On Mac, choose **Accounts** beside the tool in **General → On this Mac**, or open **Providers → Codex or Claude Code → Manage accounts**. Resume monitoring first if paused.

If Codex reports only a sign-in method, such as **API key connection**, CodeRim can show device usage. Saving a profile requires a verified account.

- Use the circular arrow (**Check sign-in again**) after changing accounts in the official tool. **Save profile**, when available, rechecks the account and workspace before saving a reference. Saving leaves your monitored profile and the CLI’s default login unchanged.
- **Open signed-in folder…** lets you add an existing `CODEX_HOME` or `CLAUDE_CONFIG_DIR` folder. For a separate login, choose **＋ Add Account…** and sign in with the official tool within five minutes. CodeRim creates a private folder in `~/Library/Application Support/CodeRim Profiles/` automatically. Your default login stays the same. Removing a saved reference leaves its folder intact.
- For **Codex**, choose **Open browser** to sign in on this Mac, or **Copy link** to sign in on another computer you own. In the other browser, sign in and copy the full address starting with `http://localhost:` from the browser, even if the page cannot load. On this Mac choose **Paste address…**, paste the address and confirm. Keep both addresses private. Only the sign-in you started can use the return address, and it expires after five minutes.
- **Use default…** lets you return to monitoring the Mac’s current sign-in. To remove a saved reference, expand an inactive profile and choose **Forget…**. The tool keeps its files and login.

| If CodeRim monitors A and you want to… | Choose this action for saved profile B |
|---|---|
| Inspect B's Codex limits | **Limits** with account limit checks enabled. B appears only in this window. Monitoring and shared readings stay on A. |
| Start a session as B | Expand B and choose **Open CLI…** to start a separate terminal. Running sessions, monitoring and the default login stay as they were. |
| Switch Codex to B | Choose **Switch…** next to B, check the account and workspace, and save your work. If Codex is running, confirm **Quit Codex and switch**. CodeRim saves the current login, applies B, verifies it and reopens Codex if it was running. Restart existing CLI and editor sessions yourself. |
| Monitor B only | For Codex, expand B and choose **Monitor only…**. For Claude Code, choose **Switch…**. Review the workspace and choose **Verify and switch**. The default login stays unchanged. |
| Change the Claude Code default | Expand B and choose **Change default…**. Close active CLI sessions and complete the official sign-in. Claude Desktop uses a separate sign-in. |

Switching to a saved Codex account uses the default file-based ChatGPT login in `~/.codex`. CodeRim keeps the departing login in a private folder under `CodeRim Profiles` so you can switch back. Protect those folders like passwords. If the file is in use, Codex declines to quit, the account changes during review, or an organization policy blocks B, the switch stops. CodeRim follows the new default after a successful switch. It keeps device history and clears the previous account’s limits and ChatGPT history consent.

If verification fails, check the official tool's login before resuming limit checks. On Windows, add an existing signed-in folder, switch the monitored profile and close active sessions before launching the CLI with that profile.

### Optional ChatGPT history

Codex can show separate server totals alongside device usage. On Mac, select Codex in **Usage → Overview** and choose **Set up ChatGPT history**. Enable **Read ChatGPT account history** and save an authorized account API token and account ID. Once connected, use **Include ChatGPT history** or **Stop including ChatGPT history** in Overview.

On Mac, choose **5 min** or **15 min** under **Account history interval**. **General → Refresh interval → Manual** stops automatic checks. **Refresh account history** requests one update. Turning off account history clears in-memory totals. **Remove setting** erases saved inputs separately.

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

On Mac, open **General → iPhone sharing → Pair iPhone** to review what will be shared. Once connected, use **General → iPhone → Preview shared data**. Task titles start off. **Share task titles** is available when **General → Analytics and limits → Sessions** is on.

Pairing sends the computer label, selected services, limits, daily totals and activity status to your chosen relay. Use **Stop sharing with phone** and check for confirmation. If the connection couldn’t be restored, also remove the computer on your iPhone. Removing a phone leaves the relay account in place. Use a test relay for test data.

## Explore usage

On Mac, open **Usage…** (⌘U). Choose **Overview** (⌘1), **Usage analytics** (⌘2) or **Limits** (⌘3). Use `⌘[` to go back from a detail. Switch to Codex with ⇧⌘1 or Claude Code with ⇧⌘2 when connected. If the analytics tab is hidden, turn on **General → Analytics and limits → Analytics**. These display options apply across services.

Select a period or chart bar to inspect the underlying models, projects and sessions. Choose 7 or 30 days to compare device tokens with messages, tool calls and skills for the monitored profile. Clear search and project filters to see the activity charts. Chats listed only in the index add no tokens.

In **Overview → Last 7 days**, a dot (●) below a bar means the total includes only part of that day. A dash (—) means the amount is unknown. Hover over a day to check the date and verified total. The chart stays hidden if CodeRim cannot determine coverage for individual days.

With an analytics chart focused, use the left and right arrow keys to move between intervals. Press Return or Space to select one. Choose **Clear interval** to return to the full range. A dash (—) indicates an unknown token count. A dated note identifies intervals with incomplete records. Changes are shown only when the comparison has a reliable baseline.

CodeRim skips individual log lines larger than 1 MiB. The date on this notice is when CodeRim detected the line. If the previous cumulative count is unknown, the first counter reading alone cannot establish new usage. When several records are incomplete, the chart explains the latest one in the interval.

API estimates use published model prices. Your subscription bill may differ. A model missing price data for part of a period still contributes tokens. Select a day with complete pricing to recalculate its cost. If files are unreadable, check the log location and access in Diagnostics before rebuilding. Earlier totals can remain visible while coverage is incomplete.

## Notch, alerts and diagnostics

- On Mac, right-click a ring and choose **Hide … from notch**, or use **Settings → Notch → Services in the notch** to pick individual services. Your selection survives restarts. Connections, usage collection, notifications and widgets stay unchanged.
- Once you make a selection, newly connected or detected services stay out of the notch. Switching off every service hides the notch. Turn a service back on in Settings or choose **Show all** to include future connections automatically.
- On Mac, turn on **Notch → Completion and input alerts** to reveal expansion and banner options. Turn on **Play sounds for enabled alerts** to choose separate sounds for completion and input requests. Limit alerts can play sounds even with task alerts off. Hiding the notch preserves alert settings. Local sounds work without banner permission. Importing Mac settings leaves task banners off.
- **Notify once when available** requires an exhausted limit and a verified identity. It works with Codex, Claude, Zed, Notion, IBM Bob and LiteLLM personal or team budgets. A fresh reading must confirm recovery on the same account. You can cancel one alert or clear all, including hidden limits.
- **Diagnostics** can record the last 128 timestamps, service IDs and result codes locally. Logging starts off. Turning it off keeps the existing file.

Four Mac widget kinds retain distinct selections. Live provider connections, installed widget upgrades, device cameras, lock screen and push delivery require separate checks. See [build instructions](../rust/README.md) and [verification status](../Documentation/RustRewrite/status.md) before relying on the preview.
