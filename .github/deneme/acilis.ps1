# Yönetici grubundaki (UAC'li) bir kullanıcının gerçek oturum açılışı; FerIDE v5.4.41 paketi, farklı koşullar.
$ErrorActionPreference = 'Continue'
$pw = 'Dn!' + [guid]::NewGuid().ToString('N').Substring(0,12); $sp = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser dene -Password $sp -PasswordNeverExpires | Out-Null
Add-LocalGroupMember 'Remote Desktop Users' dene; Add-LocalGroupMember 'Administrators' dene
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' EnableLUA 1
"UAC: $((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System').EnableLUA)"
$ts = 'HKLM:\System\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts fDenyTSConnections 0; Set-Service TermService -StartupType Manual; Start-Service TermService
New-Item C:\dene -ItemType Directory -Force | Out-Null; icacls C:\dene /grant 'dene:(OI)(CI)F' | Out-Null
Invoke-WebRequest https://github.com/avciaytug/ProjectFerIDE/releases/download/v5.4.41-beta/feride-windows-x64.zip -OutFile f.zip; Expand-Archive f.zip C:\dene\pkt
$dir = 'C:\Users\dene\AppData\Local\Programs\FerIDE'; $exe = "$dir\feride.exe"
@'
$dir = 'C:\Users\dene\AppData\Local\Programs\FerIDE'; New-Item $dir -ItemType Directory -Force | Out-Null
Copy-Item C:\dene\pkt\feride.exe $dir
'{"version":"5.4.41-beta","install_dir":"C:\\Users\\dene\\AppData\\Local\\Programs\\FerIDE","data_dir":"C:\\Users\\dene\\.feride"}' | Set-Content "$dir\install.json" -Encoding ascii
"kullanici=$env:USERNAME" | Out-File C:\dene\hazir.txt
'@ | Set-Content C:\dene\hazirla.ps1
$cred = [pscredential]::new("$env:COMPUTERNAME\dene", $sp)
Start-Process powershell.exe -Credential $cred -LoadUserProfile -WorkingDirectory C:\dene -ArgumentList '-ExecutionPolicy','Bypass','-File','C:\dene\hazirla.ps1' -Wait
"hazir: $(Get-Content C:\dene\hazir.txt)  exe=$(Test-Path $exe)"
$sid = (Get-LocalUser dene).SID.Value
$tc = 'HKCU:\Software\Microsoft\Terminal Server Client'; New-Item $tc -Force | Out-Null; Set-ItemProperty $tc AuthenticationLevelOverride 0
cmdkey /generic:TERMSRV/127.0.0.2 /user:"$env:COMPUTERNAME\dene" /pass:$pw | Out-Null
function Gorev($seviye) { @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>$sid</UserId></LogonTrigger></Triggers>
<Principals><Principal id="A"><UserId>$sid</UserId><LogonType>InteractiveToken</LogonType><RunLevel>$seviye</RunLevel></Principal></Principals>
<Settings><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>5</Priority></Settings>
<Actions Context="A"><Exec><Command>$exe</Command><Arguments>--background</Arguments></Exec></Actions></Task>
"@ }
$run = "Registry::HKEY_USERS\$sid\Software\Microsoft\Windows\CurrentVersion\Run"; $lay = "Registry::HKEY_USERS\$sid\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"
function Dene($ad, $yontem, [switch]$motw, [switch]$yonetici) {
  reg load "HKU\$sid" C:\Users\dene\NTUSER.DAT 2>&1 | Out-Null
  if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }; if (-not (Test-Path $lay)) { New-Item $lay -Force | Out-Null }
  Remove-ItemProperty $run FerIDE -ErrorAction SilentlyContinue; Remove-ItemProperty $lay $exe -ErrorAction SilentlyContinue
  Unregister-ScheduledTask FerIDE-deneme -Confirm:$false -ErrorAction SilentlyContinue
  if ($yontem -eq 'Run') { Set-ItemProperty $run FerIDE "`"$exe`" --background" } else { Register-ScheduledTask -TaskName FerIDE-deneme -Xml (Gorev $yontem) | Out-Null }
  if ($yonetici) { Set-ItemProperty $lay $exe '~ RUNASADMIN' }
  if ($motw) { Set-Content -Path $exe -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://github.com/" } else { Remove-Item -Path $exe -Stream Zone.Identifier -ErrorAction SilentlyContinue }
  [gc]::Collect(); reg unload "HKU\$sid" 2>&1 | Out-Null
  $m = Start-Process mstsc.exe '/v:127.0.0.2 /w:1280 /h:720' -PassThru; $ben = (Get-Process -Id $PID).SessionId; $e = $null; $f = $null
  for ($i=0; $i -lt 60; $i++) { Start-Sleep 1; $e = Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | ? SessionId -ne $ben | select -First 1; $f = Get-CimInstance Win32_Process -Filter "Name='feride.exe'" | select -First 1; if ($f -and $e) { break }; if ($e -and ((Get-Date) - $e.CreationDate).TotalSeconds -gt 45) { break } }
  Start-Sleep 3; $canli = [bool](Get-Process feride -ErrorAction SilentlyContinue)
  $sonuc = if ($f) { "BASLADI +$([math]::Round(($f.CreationDate - $e.CreationDate).TotalSeconds,1)) sn, 3 sn sonra calisiyor=$canli" } else { 'BASLAMADI (45 sn)' }
  $diger = (Get-CimInstance Win32_Process | ? { $_.SessionId -eq $e.SessionId -and $_.Name -in 'consent.exe','smartscreen.exe','rundll32.exe' }).Name -join ','
  $g = if ($yontem -ne 'Run') { ' gorev sonucu=0x{0:X}' -f (Get-ScheduledTaskInfo FerIDE-deneme).LastTaskResult }
  "OLCUM $ad : $sonuc$g  oturumdaki pencereler: $diger"
  if ($e) { logoff $e.SessionId }; Start-Sleep 7; Stop-Process -Id $m.Id -ErrorAction SilentlyContinue; Start-Sleep 2
}
Dene 'isinma' Run
Dene 'Run, olagan' Run
Dene 'Run, internetten indirilmis isareti' Run -motw
Dene 'Run, yonetici olarak calistir isareti' Run -yonetici
Dene 'Gorev(olagan), internetten isareti' LeastPrivilege -motw
Dene 'Gorev(olagan), yonetici isareti' LeastPrivilege -yonetici
Dene 'Gorev(en yuksek), yonetici isareti' HighestAvailable -yonetici
exit 0
