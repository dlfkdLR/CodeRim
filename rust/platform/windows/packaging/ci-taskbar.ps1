# Windows 11 ARM images have shipped with first-login UI still over the
# desktop (actions/runner-images#14069). A taskbar HWND alone does not
# guarantee that the notification area accepts registrations.
function Initialize-RunnerTaskbar {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace CodeRimCI {
    public static class Taskbar {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct IconData {
            public uint size;
            public IntPtr owner;
            public uint id, flags, callback;
            public IntPtr icon;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string tip;
            public uint state, mask;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string info;
            public uint version;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string title;
            public uint infoFlags;
            public Guid guid;
            public IntPtr balloon;
        }

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr FindWindow(string className, string title);
        [DllImport("user32.dll")]
        static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr CreateWindowEx(uint ex, string cls, string name, uint style, int x, int y,
            int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr data);
        [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr hwnd);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern IntPtr LoadIcon(IntPtr instance, IntPtr id);
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        static extern bool Shell_NotifyIcon(uint action, ref IconData data);

        public static uint Owner() {
            var taskbar = FindWindow("Shell_TrayWnd", null);
            if (taskbar == IntPtr.Zero) return 0;
            GetWindowThreadProcessId(taskbar, out uint pid);
            return pid;
        }

        public static bool SetupVisible() {
            return FindWindow("Shell_OOBEProxy", null) != IntPtr.Zero;
        }

        // Use an independent, hidden STATIC window and the shared stock icon.
        // The application's own ZIP and installed-icon tests remain mandatory.
        public static bool Probe() {
            if (Owner() == 0) return false;
            var zero = IntPtr.Zero;
            var hwnd = CreateWindowEx(0, "STATIC", "CodeRim CI", 0, 0, 0, 1, 1, zero, zero, zero, zero);
            if (hwnd == zero) throw new InvalidOperationException("No probe window");
            try {
                var data = new IconData { size = (uint)Marshal.SizeOf<IconData>(), owner = hwnd,
                    id = 1, flags = 2, icon = LoadIcon(zero, (IntPtr)32512), version = 4 };
                if (data.icon == zero) throw new InvalidOperationException("No stock icon");
                if (!Shell_NotifyIcon(0, ref data)) return false; // NIM_ADD
                try { return Shell_NotifyIcon(4, ref data); } // NIM_SETVERSION
                finally { Shell_NotifyIcon(2, ref data); } // NIM_DELETE
            } finally { DestroyWindow(hwnd); }
        }
    }
}
'@
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    $owner = [CodeRimCI.Taskbar]::Owner()
    $ready = [CodeRimCI.Taskbar]::Probe()
    Write-Host "Runner session $session, interactive=$([Environment]::UserInteractive), taskbar=$owner, stock icon=$ready."
    if ($ready) { return }

    # Only repair a disposable GitHub-hosted VM, and only its own session.
    if ($env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
        if ($Architecture -eq 'arm64') {
            # The account prompt is not always a child of UserOOBEBroker.
            # Restarting Explorer recreates the prompt (Runic-Artifex/sdk#373).
            $proxy = [CodeRimCI.Taskbar]::SetupVisible()
            $brokers = @(Get-Process -Name UserOOBEBroker -ErrorAction SilentlyContinue |
                Where-Object SessionId -eq $session)
            $overlays = @(Get-Process -Name WWAHost -ErrorAction SilentlyContinue |
                Where-Object { $_.SessionId -eq $session -and
                    ($proxy -or $_.MainWindowTitle -eq 'Microsoft account' -or
                     ($brokers.Count -and $_.Parent -and $_.Parent.Id -in $brokers.Id)) })
            Write-Host "First-login proxy=$proxy, setup hosts=$($overlays.Count)."
            foreach ($overlay in $overlays) {
                Write-Host 'Closing the first-login prompt in the disposable runner session.'
                Stop-Process -InputObject $overlay -ErrorAction SilentlyContinue
            }
        } elseif ($owner -and -not [CodeRimCI.Taskbar]::Probe()) {
            $shell = Get-Process -Id $owner -ErrorAction SilentlyContinue
            if ($shell -and $shell.SessionId -eq $session -and $shell.ProcessName -eq 'explorer') {
                Write-Host 'Restarting the unresponsive desktop shell on the disposable runner.'
                $shell | Stop-Process -ErrorAction SilentlyContinue
                Start-Sleep -Seconds 3
            }
        }
    }
    if (-not [CodeRimCI.Taskbar]::Owner()) {
        Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -WorkingDirectory $env:SystemRoot
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 30) {
        Start-Sleep -Milliseconds 500
        if ([CodeRimCI.Taskbar]::Probe()) {
            Write-Host 'Windows notification area accepted a stock icon.'
            return
        }
    }
    Write-Warning 'Stock icon registration failed. Continuing to the required application checks.'
}
