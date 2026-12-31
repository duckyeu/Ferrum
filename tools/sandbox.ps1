# Loaded by the integration tests. Only query processes parented by this test's
# browser. Never log the full command line, which can include private details.
if (-not ('FerrumTest.Token' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Principal;

namespace FerrumTest {
    public static class Token {
        [DllImport("kernel32", SetLastError = true)]
        static extern IntPtr OpenProcess(uint rights, bool inherit, int id);
        [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
        [DllImport("advapi32", SetLastError = true)]
        static extern bool OpenProcessToken(IntPtr process, uint rights, out IntPtr token);
        [DllImport("advapi32")] static extern bool IsTokenRestricted(IntPtr token);
        [DllImport("advapi32", SetLastError = true)]
        static extern bool GetTokenInformation(IntPtr token, int info, IntPtr buf, int size, out int used);

        public static string InspectRenderer(int pid) {
            IntPtr process = OpenProcess(0x1000, false, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if (process == IntPtr.Zero) throw new Win32Exception();
            IntPtr token = IntPtr.Zero, label = IntPtr.Zero;
            try {
                if (!OpenProcessToken(process, 8, out token)) throw new Win32Exception(); // TOKEN_QUERY
                int bytes;
                GetTokenInformation(token, 25, IntPtr.Zero, 0, out bytes); // TokenIntegrityLevel
                if (bytes <= 0 || bytes > 65536) throw new Win32Exception();
                label = Marshal.AllocHGlobal(bytes);
                if (!GetTokenInformation(token, 25, label, bytes, out bytes)) throw new Win32Exception();
                string sid = new SecurityIdentifier(Marshal.ReadIntPtr(label)).Value;
                if (!IsTokenRestricted(token) || (sid != "S-1-16-0" && sid != "S-1-16-4096"))
                    throw new InvalidOperationException("Renderer token did not have low or untrusted integrity and restrictions.");
                return sid;
            } finally {
                if (label != IntPtr.Zero) Marshal.FreeHGlobal(label);
                if (token != IntPtr.Zero) CloseHandle(token);
                CloseHandle(process);
            }
        }
    }
}
'@
}

function Test-FerrumRendererSandbox([System.Diagnostics.Process]$Browser) {
    $id = $Browser.Id
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $id AND Name = 'Ferrum.exe'")
    $renderers = @($children | Where-Object { $_.CommandLine -match '(?:^|\s)--type=renderer(?:\s|$)' })
    if ($Browser.HasExited -or !$renderers.Count) { throw 'No live Chromium renderer was found for this browser.' }
    foreach ($child in $children) {
        if ($child.CommandLine -match '(?:^|\s)--(no-sandbox|disable-web-security|disable-site-isolation-trials|single-process|ignore-certificate-errors)(?:[=\s]|$)') {
            throw 'Unsafe Chromium subprocess flag detected.'
        }
    }
    foreach ($renderer in $renderers) {
        $sid = [FerrumTest.Token]::InspectRenderer($renderer.ProcessId)
        Write-Host "Renderer $($renderer.ProcessId) has a restricted token and integrity SID $sid."
    }
    Write-Host "Observed $($renderers.Count) renderer(s) and $($children.Count) total browser children."
}
