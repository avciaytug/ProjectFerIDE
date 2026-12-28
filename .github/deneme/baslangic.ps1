# Gerçek oturum açılışı: yeni bir kullanıcı uzak masaüstüyle bu makineye bağlanır, Windows onun Run kayıtlarını çalıştırır.
$ErrorActionPreference = 'Continue'
$pw = 'Dn!' + [guid]::NewGuid().ToString('N').Substring(0,12); $sp = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser dene -Password $sp -PasswordNeverExpires | Out-Null
Add-LocalGroupMember 'Remote Desktop Users' dene; Add-LocalGroupMember 'Users' dene -ErrorAction SilentlyContinue
$ts = 'HKLM:\System\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts fDenyTSConnections 0; Set-ItemProperty "$ts\WinStations\RDP-Tcp" UserAuthentication 1
Set-Service TermService -StartupType Manual; Start-Service TermService; "TermService: $((Get-Service TermService).Status)"
New-Item C:\dene -ItemType Directory -Force | Out-Null; icacls C:\dene /grant 'dene:(OI)(CI)F' | Out-Null
Invoke-WebRequest https://github.com/avciaytug/ProjectFerIDE/releases/download/v5.4.40-beta/feride-windows-x64.zip -OutFile f.zip; Expand-Archive f.zip C:\dene\pkt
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
Start-Sleep 12; 'mstsc 12 sn:'; Pencereler
$t0 = Get-Date
for ($i=0; $i -lt 150; $i++) { $f = Get-CimInstance Win32_Process -Filter "Name='feride.exe'"; if ($f -and $i -gt 0) { break }; Start-Sleep 1 }
"beklenen: $([int]((Get-Date)-$t0).TotalSeconds) sn"; Start-Sleep 12
quser
Get-CimInstance Win32_Process | Where-Object { $_.Name -in 'explorer.exe','feride.exe','userinit.exe','mstsc.exe' } | Sort-Object CreationDate | ForEach-Object { "$($_.CreationDate.ToString('HH:mm:ss.f')) oturum=$($_.SessionId) $($_.Name) $($_.CommandLine)" }
"kontrol: $(Get-Content C:\dene\kontrol.txt -ErrorAction SilentlyContinue)  simdi: $(Get-Date -Format HH:mm:ss)"
Get-ChildItem C:\Users\dene\.feride\logs -ErrorAction SilentlyContinue | ForEach-Object { Get-Content $_.FullName -Encoding utf8 | Select-Object -Last 20 }
"mstsc sonda:"; Pencereler
exit 0
