Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
public static IntPtr F(uint pid, string cls, string txt){ IntPtr r=IntPtr.Zero; EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h,out p); if(p==pid){ var t=new StringBuilder(200); GetWindowTextW(h,t,200); var c=new StringBuilder(200); GetClassNameW(h,c,200); if(c.ToString()==cls && t.ToString().StartsWith(txt)) {r=h; return false;} } return true;},IntPtr.Zero); return r; }
public static bool V(IntPtr h){ return IsWindowVisible(h);} }
'@
$x = "$PWD\target\debug\feride.exe"; $env:FERIDE_HOME = 'C:\konsol'; $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
$p = Start-Process $x -ArgumentList '--background' -WorkingDirectory C:\Windows\System32 -PassThru; Start-Sleep 25
$w = [W]::F($p.Id, 'Window Class', 'FerIDE v'); $t = [W]::F($p.Id, 'tray_icon_app', '')
function D($ad) { "KONSOL $ad : gorunur=$([W]::V($w)) calisiyor=$(-not $p.HasExited) sayfa=$(node .github/deneme/sayfa.mjs)" }
D 'gizli baslangic   [False True]'
[W]::PostMessageW($t, 6002, 0, 0x202) | Out-Null; Start-Sleep 3; D 'tepsi simgesine tiklandi [True True]'
[W]::PostMessageW($w, 0x10, 0, 0) | Out-Null; Start-Sleep 3; D 'X  [False True]'
[W]::PostMessageW($t, 6002, 0, 0x202) | Out-Null; Start-Sleep 3; D 'yine tepsi simgesi [True True]'
[W]::PostMessageW($w, 0x10, 0, 0) | Out-Null; Start-Sleep 2; $q = Start-Process $x -PassThru; Start-Sleep 5; D "kisayoldan acildi, ikinci surec kapandi=$($q.HasExited) [True True]"
node .github/deneme/rpc.mjs C:\konsol\run\instance.json app.autostart
node .github/deneme/rpc.mjs C:\konsol\run\instance.json app.quit; Start-Sleep 8; "KONSOL app.quit: kapandi=$($p.HasExited)"
Get-ChildItem C:\konsol\logs | ForEach-Object { Get-Content $_.FullName -Encoding utf8 | Select-Object -Last 15 }
Remove-Item Env:FERIDE_HOME, Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
# Gerçek oturum açılışı: yeni bir kullanıcı uzak masaüstüyle bu makineye bağlanır, Windows onun Run kayıtlarını çalıştırır.
$ErrorActionPreference = 'Continue'
$pw = 'Dn!' + [guid]::NewGuid().ToString('N').Substring(0,12); $sp = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser dene -Password $sp -PasswordNeverExpires | Out-Null
Add-LocalGroupMember 'Remote Desktop Users' dene; Add-LocalGroupMember 'Users' dene -ErrorAction SilentlyContinue
$ts = 'HKLM:\System\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts fDenyTSConnections 0; Set-ItemProperty "$ts\WinStations\RDP-Tcp" UserAuthentication 1
Set-Service TermService -StartupType Manual; Start-Service TermService; "TermService: $((Get-Service TermService).Status)"
New-Item C:\dene -ItemType Directory -Force | Out-Null; icacls C:\dene /grant 'dene:(OI)(CI)F' | Out-Null
New-Item C:\dene\pkt -ItemType Directory | Out-Null; Copy-Item target\debug\feride.exe C:\dene\pkt\
@'
$env:USERPROFILE='C:\Users\dene'; $env:LOCALAPPDATA='C:\Users\dene\AppData\Local'; $env:APPDATA='C:\Users\dene\AppData\Roaming'; $env:TEMP='C:\dene'; $env:TMP='C:\dene'
Start-Process C:\dene\pkt\feride.exe -ArgumentList 'install','--yes','--no-launch','--no-path' -Wait
$exe = "$env:LOCALAPPDATA\Programs\FerIDE\feride.exe"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'; if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }
Set-ItemProperty $run FerIDE "`"$exe`" --background"
Set-ItemProperty $run Kontrol 'cmd.exe /c echo %time% > C:\dene\kontrol.txt'
"kurulu=$(Test-Path $exe) Run=$((Get-ItemProperty $run).FerIDE)" | Out-File C:\dene\hazir.txt
'@ | Set-Content C:\dene\hazirla.ps1
$cred = [pscredential]::new("$env:COMPUTERNAME\dene", $sp)
Start-Process powershell.exe -Credential $cred -LoadUserProfile -WorkingDirectory C:\dene -ArgumentList '-ExecutionPolicy','Bypass','-File','C:\dene\hazirla.ps1' -Wait
Get-Content C:\dene\hazir.txt
$tc = 'HKCU:\Software\Microsoft\Terminal Server Client'; New-Item $tc -Force | Out-Null; Set-ItemProperty $tc AuthenticationLevelOverride 0
New-Item "$tc\LocalDevices" -Force | Out-Null; Set-ItemProperty "$tc\LocalDevices" '127.0.0.2' 0xffff
cmdkey /generic:TERMSRV/127.0.0.2 /user:"$env:COMPUTERNAME\dene" /pass:$pw | Out-Null
Start-Process mstsc.exe '/v:127.0.0.2 /w:1280 /h:720'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
function Pencereler { foreach ($m in Get-Process mstsc,CredentialUIBroker -ErrorAction SilentlyContinue) { $c = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ProcessIdProperty, $m.Id)
  [Windows.Automation.AutomationElement]::RootElement.FindAll('Descendants', $c) | ForEach-Object { "  [$($_.Current.ControlType.ProgrammaticName)] $($_.Current.Name)" } | Select-Object -First 25 } }
Start-Sleep 12; $t0 = Get-Date
for ($i=0; $i -lt 150; $i++) { $f = Get-CimInstance Win32_Process -Filter "Name='feride.exe'"; if ($f -and $i -gt 0) { break }; Start-Sleep 1 }
"beklenen: $([int]((Get-Date)-$t0).TotalSeconds) sn"; Start-Sleep 12
quser
Get-CimInstance Win32_Process | Where-Object { $_.Name -in 'explorer.exe','feride.exe','userinit.exe','mstsc.exe' } | Sort-Object CreationDate | ForEach-Object { "$($_.CreationDate.ToString('HH:mm:ss.f')) oturum=$($_.SessionId) $($_.Name) $($_.CommandLine)" }
"kontrol: $(Get-Content C:\dene\kontrol.txt -ErrorAction SilentlyContinue)  simdi: $(Get-Date -Format HH:mm:ss)"
Get-ChildItem C:\Users\dene\.feride\logs -ErrorAction SilentlyContinue | ForEach-Object { Get-Content $_.FullName -Encoding utf8 | Select-Object -Last 20 }
"son otomatik baslangic: $(Get-Content C:\Users\dene\.feride\run\son-otomatik-baslangic)"
exit 0
