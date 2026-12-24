$ErrorActionPreference = 'Continue'
Set-DisplayResolution -Width 1920 -Height 1200 -Force; Set-DisplayResolution -Width 1920 -Height 1080 -Force
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public class W {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rt, B; }
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int w, int t, uint f);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref P p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
}
'@
[W]::SetProcessDPIAware() | Out-Null
"화면 " + [Windows.Forms.Screen]::PrimaryScreen.Bounds
# 예시 드라이브
@"
create vdisk file=C:\ex.vhdx maximum=200000 type=expandable
select vdisk file=C:\ex.vhdx
attach vdisk
create partition primary
format fs=ntfs label=DATA quick
assign letter=E
"@ | Set-Content -Encoding ascii dp.txt
diskpart /s dp.txt | Out-Null
label E: 자료
label D: 보관
$t = @{ docx = 'Microsoft Word 문서'; xlsx = 'Microsoft Excel 워크시트'; pptx = 'Microsoft PowerPoint 프레젠테이션'; pdf = 'PDF 문서'; jpg = 'JPG 파일'; png = 'PNG 파일'; txt = '텍스트 문서'; zip = '압축(ZIP) 폴더'; hwp = '한글 문서'; mp4 = 'MP4 파일' }
foreach ($e in $t.Keys) {
  New-Item "HKCU:\Software\Classes\Ex.$e" -Force -Value $t[$e] | Out-Null
  if ($e -in 'xlsx', 'pptx', 'hwp') { New-Item "HKCU:\Software\Classes\Ex.$e\DefaultIcon" -Force -Value 'C:\Windows\System32\imageres.dll,-102' | Out-Null }
  New-Item "HKCU:\Software\Classes\.$e" -Force -Value "Ex.$e" | Out-Null
}
function F($p, $kb, $d) {
  $f = "E:\$p"; New-Item (Split-Path $f) -ItemType Directory -Force | Out-Null
  fsutil file createnew $f ([long]($kb * 1024)) | Out-Null
  (Get-Item $f).LastWriteTime = [datetime]"2026-$d"
}
F '도서관 행사\행사 계획서.docx' 184 '12-18 10:24'
F '도서관 행사\행사 예산.xlsx' 62 '12-17 16:05'
F '도서관 행사\안내 포스터.png' 3480 '12-16 11:42'
F '도서관 행사\참가 신청 명단.xlsx' 48 '12-21 09:13'
F '도서관 행사\발표 자료.pptx' 7920 '12-19 14:30'
F '도서관 행사\행사 결과 보고서.hwp' 236 '12-22 17:51'
F '도서관 행사\장소 약도.pdf' 612 '12-10 09:40'
F '도서관 행사\준비물 목록.txt' 3 '12-15 08:55'
F '도서관 행사\회의록\1차 회의.docx' 41 '11-28 15:10'
F '도서관 행사\회의록\2차 회의.docx' 44 '12-05 15:22'
F '도서관 행사\회의록\3차 회의.docx' 39 '12-12 15:08'
F '도서관 행사\지난 행사\2025 결과 보고서.hwp' 228 '01-09 13:20'
F '사진\가을 소풍\단체 사진.jpg' 5210 '10-17 12:31'
F '사진\가을 소풍\단풍길.jpg' 4870 '10-17 13:02'
F '사진\가을 소풍\호수.jpg' 5120 '10-17 14:47'
F '사진\가을 소풍\점심.jpg' 3960 '10-17 12:05'
F '사진\가을 소풍\버스 앞에서.jpg' 4410 '10-17 09:12'
F '사진\가을 소풍\소풍 영상.mp4' 812000 '10-17 15:20'
F '사진\가을 소풍\돌아오는 길.jpg' 4030 '10-17 16:40'
F '사진\겨울 여행\눈꽃.jpg' 6020 '01-18 10:11'
F '사진\겨울 여행\여행 영상.mp4' 2460000 '01-19 17:35'
F '강의 자료\1강 소개.pptx' 4210 '09-02 09:00'
F '강의 자료\2강 자료 정리.pptx' 5630 '09-09 09:00'
F '강의 자료\3강 표와 그래프.pptx' 6180 '09-16 09:00'
F '강의 자료\4강 보고서 쓰기.pptx' 5870 '09-23 09:00'
F '강의 자료\과제 안내.docx' 58 '09-04 18:20'
F '강의 자료\성적표.xlsx' 74 '12-20 11:15'
F '강의 자료\강의 녹화 1강.mp4' 1350000 '09-02 11:00'
F '강의 자료\강의 녹화 2강.mp4' 1480000 '09-09 11:00'
F '강의 자료\참고 문헌.pdf' 9240 '08-28 10:30'
F '집안일\가계부 2026.xlsx' 133 '12-23 21:40'
F '집안일\전기 요금.pdf' 212 '12-08 08:10'
F '집안일\이사 견적서.pdf' 188 '06-14 19:25'
F '집안일\독서 보고서.hwp' 92 '07-20 20:02'
F '집안일\보험 증권.pdf' 1460 '03-02 13:45'
F '백업\전체 백업.zip' 3900000 '11-30 23:10'
foreach ($n in '행사 계획서.docx', '행사 예산.xlsx', '안내 포스터.png', '장소 약도.pdf', '준비물 목록.txt') { New-Item 'E:\백업\도서관 행사' -ItemType Directory -Force | Out-Null; Copy-Item "E:\도서관 행사\$n" 'E:\백업\도서관 행사' }
F '백업\도서관 행사\행사 예산.xlsx' 0 '12-01 10:00'
Remove-Item 'E:\백업\도서관 행사\행사 예산.xlsx'; F '백업\도서관 행사\행사 예산.xlsx' 57 '12-11 10:02'
F '백업\도서관 행사\초대장 초안.docx' 36 '12-03 11:30'
Get-ChildItem E:\ -Directory -Recurse | % { $_.LastWriteTime = [datetime]'2026-12-22 17:51' }
function Snap($name, $script, $at, $sub) {
  $env:NDIR_DATA = "$pwd\d_$name"; $env:NDIR_ZOOM = '1.5'; $env:NDIR_SCRIPT = $script; $env:USERNAME = '도서관'
  $p = Start-Process target\release\ndir.exe -PassThru
  Start-Sleep 1.5; $p.Refresh(); $h = $p.MainWindowHandle
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  [W]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $b.Width, [Windows.Forms.Screen]::PrimaryScreen.WorkingArea.Height, 0x40) | Out-Null
  [W]::SetCursorPos($b.Width - 2, $b.Height - 2) | Out-Null
  Start-Sleep $at; $p.Refresh()
  if ($sub) {
    $q = [W]::FindWindow([NullString]::Value, $sub); $w = New-Object W+R; [W]::GetWindowRect($q, [ref]$w) | Out-Null
    $ww = $w.Rt - $w.L; $wh = [Math]::Min($w.B - $w.T, 860)
    [W]::SetWindowPos($q, [IntPtr]::Zero, [int](($b.Width - $ww) / 2) + 100, 110, $ww, $wh, 0) | Out-Null; Start-Sleep 2
  }
  $r = New-Object W+R; [W]::GetClientRect($h, [ref]$r) | Out-Null; $o = New-Object W+P; [W]::ClientToScreen($h, [ref]$o) | Out-Null
  $m = New-Object Drawing.Bitmap $r.Rt, $r.B
  [Drawing.Graphics]::FromImage($m).CopyFromScreen($o.X, $o.Y, 0, 0, $m.Size)
  $s = New-Object IO.MemoryStream; $m.Save($s, [Drawing.Imaging.ImageFormat]::Png)
  $e = [Convert]::ToBase64String($s.ToArray())
  "크기 $name $($r.Rt)x$($r.B) $($s.Length)"
  for ($i = 0; $i -lt $e.Length; $i += 30000) { "SHOT $name " + $e.Substring($i, [Math]::Min(30000, $e.Length - $i)) }
  $p.Kill(); $p.WaitForExit()
}
$tree = '0.7 treeopen E:\|0.8 treeopen C:\'
Snap 'panes' "0.3 kind 5|$tree|1 active 0|1.1 nav E:\도서관 행사|1.4 active 1|1.5 nav E:\강의 자료|1.8 active 2|1.9 nav E:\사진\가을 소풍|2.2 active 3|2.3 nav E:\집안일|3 active 0|3.4 sel 발표 자료.pptx|99 show" 8
$env:NDIR_INDEX = '1'
Snap 'find' "0.3 kind 1|$tree|1 active 0|1.1 nav E:\도서관 행사|1.4 active 1|1.5 nav E:\집안일|7 active 0|8 findin E:\::ㅂㄱㅅ|99 show" 12 'N-dir 찾기'
Snap 'dups' "0.3 kind 1|$tree|1 active 0|1.1 nav E:\|1.4 active 1|1.5 nav E:\집안일|2.2 active 0|6 tool dups|9 tool dupskeep|99 show" 13 '중복 파일 찾기'
$env:NDIR_INDEX = $null
Snap 'cmp' "0.3 kind 1|$tree|1 active 0|1.1 nav E:\도서관 행사|1.4 active 1|1.5 nav E:\백업\도서관 행사|2.2 active 0|4 tool cmp|7 tool cmpmark|99 show" 11 '폴더 비교'
# 시스템 드라이브처럼 꾸민다
function G($p, $gb, $days) {
  $f = "E:\$p"; New-Item (Split-Path $f) -ItemType Directory -Force | Out-Null
  fsutil file createnew $f ([long]($gb * 1GB)) | Out-Null
  $i = Get-Item -Force $f; $i.LastWriteTime = (Get-Date).AddDays(-$days); $i.CreationTime = $i.LastWriteTime
}
G 'Windows\System32\a.dll' 21 5; G 'hiberfil.sys' 6 1; G 'pagefile.sys' 8 1; G 'Program Files\Office\a.exe' 17 90; G 'ProgramData\a.dat' 3 9
G 'Users\나\AppData\Local\Apps\a.db' 9 1; G 'Users\나\AppData\Local\Temp\설치 준비\data1.cab' 0.9 40; G 'Users\나\AppData\Local\Temp\update.tmp' 0.4 25; G 'Users\나\AppData\Local\CrashDumps\editor.dmp' 0.3 60
G 'Users\나\Downloads\프린터 설치.exe' 0.31 120; G 'Users\나\Downloads\한글 글꼴 모음.zip' 0.7 240; G 'Users\나\Downloads\강연 영상.mp4.crdownload' 0.8 33; G 'Users\나\Downloads\화상회의 설치.msi' 0.12 75
G 'Users\나\Videos\2023 가족 여행.mp4' 4.2 1100
Snap 'usage' "0.3 kind 1|$tree|1 active 0|1.1 nav E:\|1.4 active 1|1.5 nav E:\사진|2.2 active 0|4 tool usage|99 show" 10 '저장 공간 분석'
Snap 'tips' "0.3 kind 1|$tree|1 active 0|1.1 nav E:\|1.4 active 1|1.5 nav E:\사진|2.2 active 0|4 tool usage 5|99 show" 10 '저장 공간 분석'
Snap 'cdrive' "0.3 kind 1|1 active 0|1.1 nav C:\|4 tool usage|299 show" 170 '저장 공간 분석'
Snap 'cbig' "0.3 kind 1|1 active 0|1.1 nav C:\|4 tool usage 1|299 show" 120 '저장 공간 분석'
exit 0
