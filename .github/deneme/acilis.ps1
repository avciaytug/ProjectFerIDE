# Yönetici olmayan bir kullanıcının gerçek oturum açılışı: Run kaydı ile oturum görevi (Görev Zamanlayıcı) karşılaştırılır.
$ErrorActionPreference = 'Continue'
$pw = 'Dn!' + [guid]::NewGuid().ToString('N').Substring(0,12); $sp = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser dene -Password $sp -PasswordNeverExpires | Out-Null
Add-LocalGroupMember 'Remote Desktop Users' dene; Add-LocalGroupMember 'Users' dene -ErrorAction SilentlyContinue
$ts = 'HKLM:\System\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts fDenyTSConnections 0; Set-Service TermService -StartupType Manual; Start-Service TermService
New-Item C:\dene -ItemType Directory -Force | Out-Null; icacls C:\dene /grant 'dene:(OI)(CI)F' | Out-Null
@'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'; if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }
Set-ItemProperty $run Olcum 'powershell.exe -NoProfile -WindowStyle Hidden -Command "Get-Date -Format HH:mm:ss.f | Add-Content C:\dene\run.txt"'
$u = "$env:COMPUTERNAME\dene"
$xml = @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>$u</UserId></LogonTrigger></Triggers>
<Principals><Principal id="A"><UserId>$u</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>5</Priority></Settings>
<Actions Context="A"><Exec><Command>powershell.exe</Command><Arguments>-NoProfile -WindowStyle Hidden -Command "Get-Date -Format HH:mm:ss.f | Add-Content C:\dene\gorev.txt"</Arguments></Exec></Actions></Task>
"@
"yonetici mi: $(([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators'))" | Out-File C:\dene\hazir.txt
try { Register-ScheduledTask -TaskName FerIDE-olcum -Xml $xml -ErrorAction Stop | Out-Null; $k = 'tamam' } catch { $k = $_.Exception.Message }
"gorev kaydi: $k" | Out-File C:\dene\hazir.txt -Append
'@ | Set-Content C:\dene\hazirla.ps1
$cred = [pscredential]::new("$env:COMPUTERNAME\dene", $sp)
Start-Process powershell.exe -Credential $cred -LoadUserProfile -WorkingDirectory C:\dene -ArgumentList '-ExecutionPolicy','Bypass','-File','C:\dene\hazirla.ps1' -Wait
if (-not (Test-Path C:\dene\hazir.txt)) { 'HAZIRLIK OLMADI'; exit 1 }
Get-Content C:\dene\hazir.txt
$tc = 'HKCU:\Software\Microsoft\Terminal Server Client'; New-Item $tc -Force | Out-Null; Set-ItemProperty $tc AuthenticationLevelOverride 0
cmdkey /generic:TERMSRV/127.0.0.2 /user:"$env:COMPUTERNAME\dene" /pass:$pw | Out-Null
foreach ($tur in 1..4) {
  Remove-Item C:\dene\run.txt, C:\dene\gorev.txt -ErrorAction SilentlyContinue
  $m = Start-Process mstsc.exe '/v:127.0.0.2 /w:1280 /h:720' -PassThru
  for ($i=0; $i -lt 90 -and -not (Test-Path C:\dene\run.txt); $i++) { Start-Sleep 1 }; Start-Sleep 2
  $e = Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | Where-Object SessionId -ne (Get-Process -Id $PID).SessionId | Select-Object -First 1
  "OLCUM tur $tur  masaustu=$($e.CreationDate.ToString('HH:mm:ss.f'))  Run=$(Get-Content C:\dene\run.txt -ErrorAction SilentlyContinue)  gorev=$(Get-Content C:\dene\gorev.txt -ErrorAction SilentlyContinue)"
  if ($e) { logoff $e.SessionId }; Start-Sleep 6; Stop-Process -Id $m.Id -ErrorAction SilentlyContinue; Start-Sleep 3
}
exit 0
