param([string]$exe)
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
New-Item -ItemType Directory -Force shots | Out-Null
$T = "$env:USERPROFILE\T31"; $r = New-Object Random 1
foreach ($d in 'A\보고서','A\사진','A\빈폴더','B\보고서','B\메일') { New-Item -ItemType Directory -Force "$T\$d" | Out-Null }
function Bin($p, $n) { $b = New-Object byte[] $n; $r.NextBytes($b); [IO.File]::WriteAllBytes("$T\$p", $b) }
Bin 'A\투자심의자료.pdf' 3000000; Copy-Item "$T\A\투자심의자료.pdf" "$T\B"; Copy-Item "$T\A\투자심의자료.pdf" "$T\A\보고서\투자심의자료 (1).pdf"
Bin 'A\사진\현장1.jpg' 5000000; Copy-Item "$T\A\사진\현장1.jpg" "$T\B\메일\첨부.jpg"
Bin 'A\보고서\월간.xlsx' 80000; Bin 'B\보고서\월간.xlsx' 81000
foreach ($n in '마감일정.txt','apple.txt','투심위원회.docx','계약서.docx') { Set-Content "$T\A\$n" $n }
$long = "$T\A\" + (('긴폴더이름' * 8 + '\') * 7); [IO.Directory]::CreateDirectory("\\?\$long") | Out-Null; [IO.File]::WriteAllText("\\?\$($long)긴경로.txt", 'x')
function Shot($n) { $b = New-Object Drawing.Bitmap 1024, 768; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("shots/$n.png") }
$P = '0.4 kind 1|0.6 active 0|0.7 nav T31\A|1.2 active 1|1.3 nav T31\B|1.8 active 0|'
function Go($n, $s, $keys) {
  $env:NDIR_DATA = "$PWD\d-$n"; New-Item -ItemType Directory -Force $env:NDIR_DATA | Out-Null; $env:NDIR_SCRIPT = $P + $s
  $p = Start-Process $exe -PassThru -RedirectStandardOutput "shots\$n.txt" -RedirectStandardError "shots\$n.err"
  Start-Sleep 7
  if ($keys) { (New-Object -ComObject WScript.Shell).AppActivate($p.Id) | Out-Null; Start-Sleep 1; [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep 1 }
  Shot $n
  Start-Sleep 3
  if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
  "== $n : " + ((Get-Content "shots\$n.txt" -Encoding utf8 | Select-Object -Last 1)); Select-String panicked "shots\$n.err"
}
Go type '9 show' 'xntl'
Go pick '2.5 tool pick *.docx|9 show'
Go usage '2 nav T31|3 tool usage|9 show'
Go cmp '2.5 tool cmp|9 show'
Go cmpgo '2.5 tool cmp|4 tool cmpask|4.5 tool cmpgo|9 show'
"긴 경로 복사 : " + [IO.File]::Exists("\\?\" + $long.Replace('\A\','\B\') + '긴경로.txt')
Go dups '2 nav T31|3 tool dups|5 tool dupskeep|9 show'
$bin = (New-Object -ComObject Shell.Application).Namespace(10); $n0 = $bin.Items().Count
$c0 = (Get-ChildItem $T -Recurse -File).Count
Go dupsgo '2 nav T31|3 tool dups|5 tool dupskeep|5.5 tool dupsgo|9 show'
"휴지통 : $n0 -> $($bin.Items().Count), 파일 : $c0 -> $((Get-ChildItem $T -Recurse -File).Count)"
