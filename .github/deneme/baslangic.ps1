$ErrorActionPreference = 'Continue'
Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
public static List<string> L(uint pid){ var r=new List<string>(); EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h,out p); if(p==pid){ var t=new StringBuilder(200); GetWindowTextW(h,t,200); var c=new StringBuilder(200); GetClassNameW(h,c,200); r.Add("  gorunur="+IsWindowVisible(h)+" sinif="+c+" baslik="+t);} return true;},IntPtr.Zero); return r; } }
'@
function Durum($ad) {
  "=== $ad ($(Get-Date -Format HH:mm:ss))"
  Get-CimInstance Win32_Process -Filter "Name='feride.exe'" | ForEach-Object { "pid=$($_.ProcessId) $($_.CommandLine)"; [W]::L($_.ProcessId) | Where-Object { $_ -match 'FerIDE|tray' } }
}
$os = Get-CimInstance Win32_OperatingSystem; "$($os.Caption) $($os.Version)  oturum=$((Get-Process -Id $PID).SessionId)  explorer=$((Get-Process explorer -ErrorAction SilentlyContinue).Count)"
Invoke-WebRequest https://github.com/avciaytug/ProjectFerIDE/releases/download/v5.4.40-beta/feride-windows-x64.zip -OutFile f.zip
Expand-Archive f.zip pkt
Start-Process pkt/feride.exe -ArgumentList 'install','--yes','--no-launch','--no-path' -Wait
$exe = "$env:LOCALAPPDATA\Programs\FerIDE\feride.exe"; $inst = "$HOME\.feride\run\instance.json"
"kurulu: $(Test-Path $exe)"
Start-Process $exe -ArgumentList '--background' -WorkingDirectory C:\Windows\System32
Start-Sleep 20; Durum 'dogrudan --background, 20 sn'
Start-Process $exe; Start-Sleep 6; Durum 'yeniden acildi: pencere gorunmeli'
node .github/deneme/rpc.mjs $inst app.autostart_set '{"enabled":true}'
node .github/deneme/rpc.mjs $inst app.autostart
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
"Run: $((Get-ItemProperty $run).FerIDE)"
node .github/deneme/rpc.mjs $inst app.quit; Start-Sleep 8; Durum 'cikis sonrasi (bos olmali)'
# Windows'un Run kayıtlarını kendisinin çalıştırması
Start-Process runonce.exe -ArgumentList '/AlternateShellStartup'; Start-Sleep 25; Durum 'Windows Run kaydini calistirdi'
node .github/deneme/rpc.mjs $inst app.autostart
"--- gunluk"; Get-ChildItem "$HOME\.feride\logs" | ForEach-Object { $_.Name; Get-Content $_.FullName -Encoding utf8 | Select-Object -Last 60 }
"--- olay gunlugu"; Get-WinEvent -FilterHashtable @{LogName='Application'; StartTime=(Get-Date).AddMinutes(-10)} -ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'feride' } | Select-Object -First 5 | Format-List TimeCreated,Message
exit 0
