$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Text; using System.Runtime.InteropServices;
public class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
[StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rt,B; }
[DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr h, int i);
[DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] static extern bool SetProcessDPIAware();
public static string Orb(){ string o=null; EnumWindows((h,l)=>{ var c=new StringBuilder(99); GetClassNameW(h,c,99); if(c.ToString()=="FerIDEBulutsu" && IsWindowVisible(h)){ R r; GetWindowRect(h,out r); o=r.L+","+r.T+","+(r.Rt-r.L)+","+(r.B-r.T)+","+GetWindowLongW(h,-20).ToString("X")+","+(GetForegroundWindow()==h);} return true;},IntPtr.Zero); return o; }
[DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
public static int Kapat(){ int n=0; EnumWindows((h,l)=>{ var t=new StringBuilder(99); GetWindowTextW(h,t,99); if(t.ToString().StartsWith("FerIDE v") && IsWindowVisible(h)){ PostMessageW(h,0x10,IntPtr.Zero,IntPtr.Zero); n++; } return true;},IntPtr.Zero); return n; }
public static bool Main(){ bool v=false; EnumWindows((h,l)=>{ var t=new StringBuilder(99); GetWindowTextW(h,t,99); if(t.ToString().StartsWith("FerIDE v") && IsWindowVisible(h)) v=true; return true;},IntPtr.Zero); return v; } }
'@
$x = 'C:\prog\feride.exe'; $env:FERIDE_HOME = 'C:\ev'; $inst = 'C:\ev\run\instance.json'; $env:FERIDE_LOG = 'info,hyper=warn,reqwest=warn'
New-Item C:\ev\models -ItemType Directory -Force | Out-Null
$t = Get-Date; & $x setup llama uv voice 2>&1 | Select-Object -Last 12; "SES kurulum $([int]((Get-Date)-$t).TotalSeconds) sn"
Invoke-WebRequest 'https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_k_m.gguf' -OutFile C:\ev\models\qwen.gguf
Add-Content C:\ev\config.toml "`n"; $c = Get-Content C:\ev\config.toml -Raw
$c = $c -replace '(?m)^wake_word = false','wake_word = true' -replace '(?m)^auto_start = false',"auto_start = true`nselected = 'C:\ev\models\qwen.gguf'"; Set-Content C:\ev\config.toml $c -NoNewline
Select-String -Path C:\ev\config.toml -Pattern 'wake_word|auto_start|selected|nebula|close_to' | % { "SES ayar $($_.Line)" }
# 1) sahte mikrofon kaydı
Start-Process $x -ArgumentList 'serve'; for ($i=0; $i -lt 60 -and -not (Test-Path $inst); $i++) { Start-Sleep 1 }
node .github/deneme/mikrofon.mjs $inst C:\ev\mic.wav
node .github/deneme/rpc.mjs $inst app.quit; Start-Sleep 8; Get-Process feride,llama-server -ErrorAction SilentlyContinue | Stop-Process -Force
# 2) pencere hiç açılmadan
$env:FERIDE_TEST_BROWSER_ARGS = '--remote-debugging-port=9333 --use-fake-ui-for-media-stream --use-fake-device-for-media-stream --use-file-for-fake-audio-capture=C:\ev\mic.wav --disable-audio-output'
$orb = Start-ThreadJob { param($src) Add-Type -AssemblyName System.Drawing
  $t0 = Get-Date; $son = ''; while (((Get-Date)-$t0).TotalSeconds -lt 500) { $o = [W]::Orb(); $s = 'yok'
    if ($o) { $q = $o.Split(','); $b = New-Object Drawing.Bitmap 30,30; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen([int]$q[0]+[int]$q[2]/2-15,[int]$q[1]+[int]$q[3]/2-15,0,0,$b.Size); $r=0;$gr=0;$bl=0; foreach($i in 0,7,14,21,28){foreach($j in 0,7,14,21,28){$c=$b.GetPixel($i,$j);$r+=$c.R;$gr+=$c.G;$bl+=$c.B}}; $r=[int]($r/25);$gr=[int]($gr/25);$bl=[int]($bl/25)
      $ad = if ($r -gt 190 -and $gr -gt 190 -and $bl -gt 200 -and ([Math]::Max($r,[Math]::Max($gr,$bl))-[Math]::Min($r,[Math]::Min($gr,$bl))) -lt 40) {'BEYAZ'} elseif ($gr -gt $r*1.12 -and $gr -gt $bl*1.12) {'YESIL'} elseif ($r -gt $bl*1.15 -and $r -gt $gr*1.15) {'KIRMIZI'} elseif ($r -gt $gr*1.08 -and $bl -gt $gr*1.15) {'MOR'} elseif ($bl -gt $r*1.12) {'MAVI'} else {'gecis'}; $s = $ad; $b.Dispose() }
    if ($s -ne $son -and $s -ne 'gecis') { "BULUTSU $([int]((Get-Date)-$t0).TotalSeconds) sn $s $(if($o){"rgb=$r,$gr,$bl konum=$o"})"; $son = $s }; Start-Sleep -Milliseconds 250 } }
$p = Start-Process $x -WorkingDirectory C:\Windows\System32 -PassThru
$kapat = Start-ThreadJob { foreach ($bekle in 30, 120) { Start-Sleep $bekle; "SES $([W]::Kapat()) penceresine X gonderildi; 2 sn sonra gorunur=$(Start-Sleep 2; [W]::Main())"; if ($bekle -eq 30) { Start-Sleep 100; $q = Start-Process C:\prog\feride.exe -PassThru; Start-Sleep 5; "SES yeniden acildi: gorunur=$([W]::Main())" } } }
node .github/deneme/izle.mjs 400; Receive-Job $kapat -Wait
"SES ana pencere gorunur mu: $([W]::Main())  calisiyor=$(-not $p.HasExited)  islemci=$([int]$p.TotalProcessorTime.TotalSeconds) sn"
node .github/deneme/rpc.mjs $inst app.quit
Receive-Job $orb -Wait
Get-ChildItem C:\ev\logs | ? Name -like 'feride.log*' | % { Get-Content $_.FullName -Encoding utf8 | Select-Object -Last 45 | % { "GUNLUK $_" } }
exit 0
