# Yönetici grubundaki (UAC'li) bir kullanıcının gerçek oturum açılışı; FerIDE v5.4.41 paketi, farklı koşullar.
$ErrorActionPreference = 'Continue'
$pw = 'Dn!' + [guid]::NewGuid().ToString('N').Substring(0,12); $sp = ConvertTo-SecureString $pw -AsPlainText -Force
New-LocalUser dene -Password $sp -PasswordNeverExpires | Out-Null
Add-LocalGroupMember 'Remote Desktop Users' dene
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' EnableLUA 1
"UAC: $((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System').EnableLUA)"
$ts = 'HKLM:\System\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $ts fDenyTSConnections 0; Set-Service TermService -StartupType Manual; Start-Service TermService
New-Item C:\dene -ItemType Directory -Force | Out-Null; icacls C:\dene /grant 'dene:(OI)(CI)F' | Out-Null
New-Item C:\dene\pkt -ItemType Directory | Out-Null; Copy-Item target\debug\feride.exe C:\dene\pkt\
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
$run = "Registry::HKEY_USERS\$sid\Software\Microsoft\Windows\CurrentVersion\Run"; $lay = "Registry::HKEY_USERS\$sid\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"
$ben = (Get-Process -Id $PID).SessionId; $inst = 'C:\Users\dene\.feride\run\instance.json'
function Kovan($is) { reg load "HKU\$sid" C:\Users\dene\NTUSER.DAT 2>&1 | Out-Null; & $is; [gc]::Collect(); [gc]::WaitForPendingFinalizers(); reg unload "HKU\$sid" 2>&1 | Out-Null }
function Oturum($ad, $icerde) {
  Remove-Item $inst -ErrorAction SilentlyContinue
  $m = Start-Process mstsc.exe '/v:127.0.0.2 /w:1280 /h:720' -PassThru; $e = $null; $f = $null
  for ($i=0; $i -lt 60; $i++) { Start-Sleep 1; $e = Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | ? SessionId -ne $ben | select -First 1; $f = Get-CimInstance Win32_Process -Filter "Name='feride.exe'" | select -First 1; if ($f -and $e) { break }; if ($e -and ((Get-Date) - $e.CreationDate).TotalSeconds -gt 45) { break } }
  Start-Sleep 12
  "OLCUM $ad : $(if ($f) { "BASLADI +$([math]::Round(($f.CreationDate - $e.CreationDate).TotalSeconds,1)) sn, 12 sn sonra calisiyor=$([bool](Get-Process feride -ErrorAction SilentlyContinue))" } else { 'BASLAMADI (45 sn)' })"
  if ($icerde) { & $icerde }
  if ($e) { logoff $e.SessionId }; Start-Sleep 7; Stop-Process -Id $m.Id -ErrorAction SilentlyContinue; Start-Sleep 2
}
function Durum { "OLCUM    kayit: Run=$((Get-ItemProperty $run -ErrorAction SilentlyContinue).FerIDE)  gorev=$((Get-ScheduledTask | ? TaskName -like 'FerIDE*').TaskName)  $((Get-ScheduledTask | ? TaskName -like 'FerIDE*').Actions.Execute)" }
function Rpc($m, $p='{}') { "OLCUM    $(node .github/deneme/rpc.mjs $inst $m $p)" }
Kovan { if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }; if (-not (Test-Path $lay)) { New-Item $lay -Force | Out-Null }; Set-ItemProperty $run FerIDE "`"$exe`" --background" }
Oturum '1 eski kayitla (tasinmali)' { Durum; Rpc 'app.autostart' }
Oturum '2 yeni gorevle' { Rpc 'app.autostart' }
Set-Content -Path $exe -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3"
Oturum '3 internetten indirilmis isareti' { Rpc 'app.autostart' }
Kovan { Set-ItemProperty $lay $exe '~ RUNASADMIN' }
Oturum '4 yonetici isareti (baslamamali)' { "OLCUM    gorev sonucu=0x{0:X}" -f (Get-ScheduledTask | ? TaskName -like 'FerIDE*' | Get-ScheduledTaskInfo).LastTaskResult }
Kovan { Remove-ItemProperty $lay $exe }
Oturum '5 isaret kalkinca' { Rpc 'app.autostart'; Set-ItemProperty $lay $exe '~ RUNASADMIN HIGHDPIAWARE'; Rpc 'app.autostart'; Rpc 'app.autostart_clear_admin'; "OLCUM    kalan uyumluluk: $((Get-ItemProperty $lay).$exe)"; Rpc 'app.autostart_set' '{"enabled":false}'; Durum; Rpc 'app.autostart_set' '{"enabled":true}'; Durum }
Get-ChildItem C:\Users\dene\.feride\logs | ForEach-Object { Get-Content $_.FullName -Encoding utf8 | ? { $_ -match 'açılış|bildir|taşın|görev|tepsi|başladı|hata' } | Select-Object -Last 25 | % { "GUNLUK $_" } }
exit 0
