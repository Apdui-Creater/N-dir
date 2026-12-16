# -*- coding: utf-8 -*-
"""N-dir 배포 파일 만들기 — 파이썬이 없는 컴퓨터에서도 쓸 수 있는 설치 파일

실행:  python build_ndir.py        (윈도우에서 실행하면 윈도우용, 맥에서 실행하면 맥용이 만들어짐)
       ※ 실행 파일은 '만든 운영체제용'으로만 만들어진다. 맥용은 반드시 맥에서 이 명령을 돌려야 함.

■ 윈도우에서 만들어지는 것 (_배포 폴더)
  · N-dir_v버전_Setup.exe        ← 설치 파일 하나. 받은 사람은 더블클릭만 하면 됨
  · N-dir_v버전_설치_날짜.zip     ← 같은 내용의 Zip(풀어서 설치.bat). exe 를 막는 PC 용 예비
■ 맥에서 만들어지는 것 (_배포 폴더)
  · N-dir_v버전_mac_칩종류.dmg   ← 열어서 N-dir 를 '응용 프로그램' 폴더로 끌어다 놓으면 설치

■ 맥에서 만드는 법
  1) 이 폴더의 ib_explorer.pyw, ndir.ico, ndir.png, build_ndir.py 네 파일과 licenses 폴더를 맥으로 복사
  2) 터미널에서 그 폴더로 이동한 뒤
        python3 -m venv venv && source venv/bin/activate
        pip install PySide6-Essentials pyinstaller
        python build_ndir.py
  3) _배포 폴더에 .dmg 가 생김. (애플 실리콘 맥에서 만들면 애플 실리콘용, 인텔 맥에서 만들면 인텔용)

버전은 ib_explorer.pyw 의 VERSION 을 따른다. 같은 이름의 파일이 있으면 덮어쓰지 않고 _2, _3 … 으로 만든다.
배포 파일에는 프로그램만 들어가고, 내 설정(settings.json: 즐겨찾기·배치·폴더 경로)은 들어가지 않는다.
"""
import datetime as dt
import os
import platform
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
WORK, OUT = HERE / '_build', HERE / '_배포'
SRC, ICON, PNG = HERE / 'ib_explorer.pyw', HERE / 'ndir.ico', HERE / 'ndir.png'
LIC = HERE / 'licenses'                                         # 오픈소스 라이선스 고지·전문(프로그램과 함께 배포)
WIN, MAC = sys.platform == 'win32', sys.platform == 'darwin'

INSTALL_BAT = r'''@echo off
setlocal
set "DEST=%LOCALAPPDATA%\Programs\N-dir"
echo.
echo  N-dir 설치: %DEST%
echo  (관리자 권한 없이 내 계정에만 설치됩니다. 이미 있으면 새 판으로 바꿉니다.)
echo.
if not exist "%~dp0N-dir\N-dir.exe" (
  echo  [오류] Zip 을 먼저 전부 풀어 주세요. 압축 프로그램 안에서 바로 실행하면 설치되지 않습니다.
  pause & exit /b 1
)
tasklist /fi "imagename eq N-dir.exe" 2>nul | find /i "N-dir.exe" >nul && (
  echo  [안내] N-dir 가 실행 중입니다. 닫은 뒤 아무 키나 누르세요.
  pause >nul
)
rem 프로그램 폴더를 새 판과 똑같이 맞춤(이전 판에만 있던 파일은 정리). 내 설정은 다른 곳에 있어 그대로 유지됨
robocopy "%~dp0N-dir" "%DEST%" /MIR /NFL /NDL /NJH /NJS /NP >nul
if errorlevel 8 (
  echo  [오류] 파일 복사에 실패했습니다.
  pause & exit /b 1
)
echo  파일 복사 완료. 이어서 뜨는 창에서 바로가기를 만들 곳을 고르세요.
start "" /wait "%DEST%\N-dir.exe" --setup
echo  설치가 끝났습니다. 이 창은 곧 닫힙니다.
timeout /t 3 >nul
'''

# 설치 파일(Setup.exe) 안에서 도는 작은 프로그램: 묶어 둔 프로그램 폴더를 풀어 놓고 마무리 창(--setup)을 띄움
SETUP_STUB = r'''# -*- coding: utf-8 -*-
import ctypes, os, shutil, subprocess, sys, zipfile

APP, VER = 'N-dir', '@VER@'


def msg(text, flags=0x40):
    return ctypes.windll.user32.MessageBoxW(None, text, f'{APP} {VER} 설치', flags | 0x10000 | 0x40000)


def running():
    try:
        out = subprocess.run(['tasklist', '/fi', 'imagename eq N-dir.exe', '/fo', 'csv', '/nh'], capture_output=True,
                             creationflags=0x08000000).stdout.decode('cp949', 'replace')
        return 'n-dir.exe' in out.lower()
    except OSError:
        return False


def main():
    dest = os.path.join(os.environ.get('LOCALAPPDATA') or os.path.expanduser('~'), 'Programs', APP)
    old = os.path.exists(os.path.join(dest, 'N-dir.exe'))
    text = f'{APP} {VER} 을(를) 설치합니다.\n\n설치 위치: {dest}\n관리자 권한 없이 내 계정에만 설치됩니다.\n'
    if old:
        text += '\n이미 설치된 N-dir 를 이 버전으로 바꿉니다.\n즐겨찾기·창 배치 등 내 설정은 그대로 유지됩니다.\n'
    if msg(text + '\n계속할까요?', 0x24) != 6:                      # 예/아니요
        return
    while running():
        if msg('N-dir 가 실행 중입니다.\nN-dir 를 닫은 뒤 [확인] 을 눌러 주세요.', 0x31) != 1:
            return
    payload = os.path.join(getattr(sys, '_MEIPASS', os.path.dirname(os.path.abspath(__file__))), 'payload.zip')
    new, bak = dest + '.new', dest + '.old'
    try:
        shutil.rmtree(new, ignore_errors=True)
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with zipfile.ZipFile(payload) as z:
            z.extractall(new)                                      # 먼저 옆에 다 풀어 놓고
        if os.path.isdir(dest):                                    # 그다음 한 번에 바꿔치기(중간에 실패해도 기존 것이 남도록)
            shutil.rmtree(bak, ignore_errors=True)
            os.rename(dest, bak)
        os.rename(new, dest)
        shutil.rmtree(bak, ignore_errors=True)
    except OSError as e:
        if not os.path.isdir(dest) and os.path.isdir(bak):
            try:
                os.rename(bak, dest)
            except OSError:
                pass
        shutil.rmtree(new, ignore_errors=True)
        msg(f'설치하지 못했습니다.\n\n{e}\n\nN-dir 가 켜져 있으면 닫고 다시 실행해 주세요.', 0x10)
        return
    subprocess.Popen([os.path.join(dest, 'N-dir.exe'), '--setup'])  # 바로가기 만들 곳을 고르는 마무리 창


if __name__ == '__main__':
    main()
'''

README = '''N-dir — 탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램
버전 {ver} ({date})

■ 설치 (윈도우)
  [설치 파일] N-dir_v{ver}_Setup.exe 를 더블클릭 → [예] → 바로가기 만들 곳을 고르고 [완료]
  [Zip]      Zip 을 아무 폴더에나 전부 풀고 '설치.bat' 을 더블클릭 → 바로가기 만들 곳을 고르고 [완료]
     - 'Windows의 PC 보호' 창이 뜨면 [추가 정보] → [실행] 을 누릅니다(회사에서 만든 프로그램이라 서명이 없어 뜨는 안내입니다).
     - 마무리 창에서 바탕화면 바로가기 / 시작 메뉴 등록 / 바로 실행 여부를 고를 수 있습니다.
  ※ 파이썬 등 다른 프로그램을 따로 설치할 필요가 없습니다.

■ 설치되는 곳
  프로그램: %LOCALAPPDATA%\\Programs\\N-dir
  내 설정 : %APPDATA%\\N-dir\\settings.json (즐겨찾기·창 배치·글자색) / 오류 기록 error.log

■ 새 판으로 바꾸기
  새 설치 파일(또는 새 Zip 의 설치.bat)을 실행하면 같은 자리에 새 판이 설치되고, 내 설정(즐겨찾기·창 배치 등)은 그대로 유지됩니다.
  (N-dir 가 켜져 있으면 먼저 닫아 주세요. 지금 버전은 '정보 > N-dir 정보' 에서 확인)

■ 지우기
  위 두 폴더와 바탕화면·시작 메뉴의 N-dir 바로가기를 지우면 됩니다.

■ 오류 보고·개선 요청
  프로그램의 '정보 > 오류 보고 / 개선 제안' 을 누르거나 ndir.supply@gmail.com 으로 보내 주세요.

■ 오픈소스 라이선스
  N-dir 는 Qt for Python(PySide6, LGPL v3) 등 오픈소스를 사용합니다. 고지와 라이선스 전문은 함께 들어 있는 licenses 폴더,
  또는 프로그램의 '정보 > 오픈소스 라이선스' 에서 볼 수 있습니다.

■ 쓰는 법 (프로그램 안에서 F1 을 누르면 단축키 전체가 나옵니다)
  · 창 추가: 각 창 오른쪽 위의 창 추가 단추 → 위·아래·왼쪽·오른쪽 중 붙일 자리 선택. 화면 오른쪽·아래 끝의 '+' 띠로도 추가
  · 창 옮기기: 각 창 왼쪽 위의 손잡이(점 6개)를 끌어 다른 창 옆·가운데(자리 바꾸기)·화면 맨 끝(길게 붙이기)에 놓기. Ctrl+Z 로 되돌리기
  · 배치: 맨 위 오른쪽의 배치 단추(Ctrl+1~4), '배치' 메뉴에서 현재 배치 저장·불러오기. 끌 때의 배치는 다음에 그대로 열림
  · 정렬: 각 창의 정렬 단추 또는 열 제목 클릭. 날짜별 묶음(오늘/어제…) 없이 고른 순서로만 정렬
  · 찾기: F3 (하위 폴더 포함 이름 찾기) / 필터: Ctrl+F (지금 폴더 안에서 걸러 보기) / 폴더 크기 계산: Ctrl+F9
  · 탭: Ctrl+T 새 탭, Ctrl+W 닫기, Ctrl+Tab 다음 탭 / Tab 다음 창 / 주소: Ctrl+L / 즐겨찾기: Ctrl+D / 폴더 트리: F9
  · 파일: 복사 Ctrl+C, 잘라내기 Ctrl+X, 붙여넣기 Ctrl+V, 이름 바꾸기 F2, 삭제 Del(휴지통), 새 폴더 Ctrl+N
  · 창이 좁으면 덜 쓰는 단추부터 숨겨집니다(넓히면 다시 나옴). 숨겨진 기능은 우클릭 메뉴·위쪽 메뉴·단축키로 쓸 수 있습니다.
'''

README_MAC = '''N-dir (맥용) — 탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램
버전 {ver} ({date})

■ 설치
  1. 이 창에서 N-dir 를 옆의 '응용 프로그램(Applications)' 폴더로 끌어다 놓습니다.
  2. 응용 프로그램 폴더에서 N-dir 를 한 번 엽니다. "열리지 않음(Not Opened)" 창이 뜨면 [완료(Done)] 를 누릅니다.
     (이 창 안에서 바로 열지 말고, 반드시 응용 프로그램 폴더로 옮긴 뒤에 엽니다.)
  3. 시스템 설정 > 개인정보 보호 및 보안 을 열고 아래로 내려, N-dir 옆의 [그래도 열기(Open Anyway)] 를 누른 뒤 암호를 입력합니다.
     (서명이 없는 프로그램이라 처음 한 번만 이렇게 엽니다. macOS 14 이하에서는 2~3번 대신
      N-dir 를 Control+클릭(오른쪽 클릭) → [열기] → [열기] 를 눌러도 됩니다.)
     Intel용을 Apple Silicon 맥에서 열 때 Rosetta 설치를 물으면 [설치] 를 누릅니다.
  4. 문서·바탕화면·다운로드 폴더를 처음 열 때 접근 허용을 묻는 창이 뜨면 [허용] 을 누릅니다.

■ 내 설정이 저장되는 곳
  ~/Library/Application Support/N-dir/settings.json (즐겨찾기·창 배치·글자색) / 오류 기록 error.log

■ 새 판으로 바꾸기 / 지우기
  새 N-dir 를 응용 프로그램 폴더에 다시 끌어다 놓고 [대치]. 지울 때는 응용 프로그램 폴더의 N-dir 를 휴지통으로.

■ 윈도우판과 다른 점
  · 단축키의 Ctrl 은 맥에서 Command(⌘) 키입니다. (예: 새 탭 ⌘T, 복사 ⌘C)
  · 삭제는 휴지통으로 옮깁니다. 같은 이름이 있는 곳에 붙여 넣으면 덮어쓰지 않고 '이름 - 복사본' 으로 만듭니다.
  · 윈도우 전용 기능(윈도우 우클릭 메뉴, 명령 프롬프트, 자동 실행 등록, 네트워크 드라이브 연결)은 없습니다.

■ 오픈소스 라이선스
  N-dir 는 Qt for Python(PySide6, LGPL v3) 등 오픈소스를 사용합니다. 고지와 라이선스 전문은 함께 들어 있는 licenses 폴더,
  또는 프로그램의 '정보 > 오픈소스 라이선스' 에서 볼 수 있습니다.

■ 오류 보고·개선 요청
  프로그램의 '정보 > 오류 보고 / 개선 제안' 을 누르거나 ndir.supply@gmail.com 으로 보내 주세요.
'''


LIC_DATA = ['--add-data', f'{LIC}{os.pathsep}licenses'] if LIC.is_dir() else []


def run(*cmd, check=True):
    print('>', ' '.join(str(c) for c in cmd[:6]), '…' if len(cmd) > 6 else '', flush=True)
    return subprocess.run([str(c) for c in cmd], check=check).returncode


def fresh(path):
    """같은 이름이 있으면 덮어쓰지 않고 _2, _3 … 을 붙인 새 경로"""
    cand, n = path, 2
    while cand.exists():
        cand, n = path.with_name(f'{path.stem}_{n}{path.suffix}'), n + 1
    return cand


def version():
    m = re.search(r"^VERSION = '([^']+)'", SRC.read_text(encoding='utf-8'), re.M)
    return m.group(1) if m else '0'


def mb(path):
    return f'{path.stat().st_size / 2**20:,.0f}MB'


def build_windows(ver, today):
    data = ['--add-data', f'{ICON}{os.pathsep}.'] + (['--add-data', f'{PNG}{os.pathsep}.'] if PNG.exists() else []) + LIC_DATA
    run(sys.executable, '-m', 'PyInstaller', '--noconfirm', '--clean', '--windowed', '--onedir', '--name', 'N-dir',
        '--icon', ICON, *data,
        '--hidden-import', 'pythoncom', '--hidden-import', 'win32com.shell.shell', '--hidden-import', 'win32com.shell.shellcon',
        '--distpath', WORK / 'dist', '--workpath', WORK / 'work', '--specpath', WORK, '--log-level', 'WARN', SRC)
    app = WORK / 'dist' / 'N-dir'
    if not (app / 'N-dir.exe').exists():
        sys.exit('N-dir.exe 가 만들어지지 않았습니다. 위 메시지를 확인하세요.')
    files = [f for f in app.rglob('*') if f.is_file()]
    lics = sorted(f for f in LIC.glob('*.txt')) if LIC.is_dir() else []
    if not lics:
        print('  [주의] licenses 폴더가 없어 오픈소스 라이선스 고지가 빠집니다. 공개 배포 전에 넣어 주세요.')
    readme = ('﻿' + README.format(date=today, ver=ver)).replace('\n', '\r\n').encode('utf-8')

    # 1) Zip (풀어서 설치.bat)
    zpath = fresh(OUT / f'N-dir_v{ver}_설치_{today}.zip')
    with zipfile.ZipFile(zpath, 'w', zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        z.writestr('N-dir_설치/설치.bat', INSTALL_BAT.replace('\n', '\r\n').encode('cp949'))
        z.writestr('N-dir_설치/사용법.txt', readme)
        for f in files:
            z.write(f, f'N-dir_설치/N-dir/{f.relative_to(app).as_posix()}')
        for f in lics:                                             # 라이선스 고지·전문은 눈에 띄는 곳에도 한 벌
            z.write(f, f'N-dir_설치/licenses/{f.name}'); z.write(f, f'N-dir_설치/N-dir/licenses/{f.name}')

    # 2) 설치 파일 하나(Setup.exe): 프로그램 폴더를 통째로 품은 작은 설치 프로그램
    stage = WORK / 'setup'
    shutil.rmtree(stage, ignore_errors=True); stage.mkdir(parents=True)
    payload = stage / 'payload.zip'
    with zipfile.ZipFile(payload, 'w', zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        z.writestr('사용법.txt', readme)
        for f in files:
            z.write(f, f.relative_to(app).as_posix())
        for f in lics:
            z.write(f, f'licenses/{f.name}')
    stub = stage / 'ndir_setup.py'
    stub.write_text(SETUP_STUB.replace('@VER@', ver), encoding='utf-8')
    name = f'N-dir_v{ver}_Setup'
    run(sys.executable, '-m', 'PyInstaller', '--noconfirm', '--clean', '--windowed', '--onefile', '--name', name,
        '--icon', ICON, '--add-data', f'{payload}{os.pathsep}.',
        '--distpath', stage / 'dist', '--workpath', stage / 'work', '--specpath', stage, '--log-level', 'WARN', stub)
    built = stage / 'dist' / f'{name}.exe'
    if not built.exists():
        sys.exit('설치 파일(Setup.exe)이 만들어지지 않았습니다. 위 메시지를 확인하세요. (Zip 은 만들어졌습니다: ' + str(zpath) + ')')
    exe = fresh(OUT / f'{name}.exe')
    shutil.copy2(built, exe)

    size = sum(f.stat().st_size for f in files)
    print(f'\n완료 — 버전 {ver} (설치하면 {size / 2**20:,.0f}MB, 파일 {len(files):,}개)')
    print(f'  [설치 파일] {exe}   ({mb(exe)})   ← 이것 하나만 전달하면 됩니다. 받은 사람은 더블클릭')
    print(f'  [Zip 예비 ] {zpath}   ({mb(zpath)})   ← exe 를 받을 수 없는 PC 용. 풀어서 설치.bat')


def make_icns():
    """ndir.png → ndir.icns (맥 기본 도구 sips·iconutil 사용). 못 만들면 None → 기본 아이콘"""
    if not PNG.exists():
        return None
    iconset = WORK / 'ndir.iconset'
    shutil.rmtree(iconset, ignore_errors=True); iconset.mkdir(parents=True)
    try:
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                px = size * scale
                out = iconset / (f'icon_{size}x{size}.png' if scale == 1 else f'icon_{size}x{size}@2x.png')
                subprocess.run(['sips', '-z', str(px), str(px), str(PNG), '--out', str(out)], check=True, capture_output=True)
        icns = WORK / 'ndir.icns'
        subprocess.run(['iconutil', '-c', 'icns', str(iconset), '-o', str(icns)], check=True, capture_output=True)
        return icns
    except (OSError, subprocess.CalledProcessError) as e:
        print(f'  (아이콘을 만들지 못해 기본 아이콘으로 진행: {e})')
        return None


def build_mac(ver, today):
    WORK.mkdir(exist_ok=True)
    icns = make_icns()
    data = [x for f in (PNG, ICON) if f.exists() for x in ('--add-data', f'{f}{os.pathsep}.')] + LIC_DATA
    run(sys.executable, '-m', 'PyInstaller', '--noconfirm', '--clean', '--windowed', '--name', 'N-dir',
        *(['--icon', icns] if icns else []), *data, '--osx-bundle-identifier', 'app.ndir.fileexplorer',
        '--distpath', WORK / 'dist', '--workpath', WORK / 'work', '--specpath', WORK, '--log-level', 'WARN', SRC)
    app = WORK / 'dist' / 'N-dir.app'
    if not app.exists():
        sys.exit('N-dir.app 이 만들어지지 않았습니다. 위 메시지를 확인하세요.')
    chip = 'AppleSilicon' if platform.machine() == 'arm64' else 'Intel'
    stage = WORK / 'dmg'
    shutil.rmtree(stage, ignore_errors=True); stage.mkdir(parents=True)
    run('ditto', app, stage / 'N-dir.app')                          # 맥 앱은 ditto 로 복사해야 속성이 보존됨
    os.symlink('/Applications', stage / '응용 프로그램')
    (stage / '사용법.txt').write_text(README_MAC.format(date=today, ver=ver), encoding='utf-8')
    if LIC.is_dir():
        shutil.copytree(LIC, stage / 'licenses')
    dmg = fresh(OUT / f'N-dir_v{ver}_mac_{chip}.dmg')
    rc = run('hdiutil', 'create', '-volname', f'N-dir {ver}', '-srcfolder', stage, '-ov', '-format', 'UDZO', dmg, check=False)
    if rc != 0 or not dmg.exists():                                 # dmg 를 못 만들면 Zip 으로
        dmg = fresh(OUT / f'N-dir_v{ver}_mac_{chip}.zip')
        run('ditto', '-c', '-k', '--keepParent', app, dmg)
    print(f'\n완료 — 버전 {ver} ({chip} 맥용)')
    print(f'  {dmg}   ({mb(dmg)})')
    print('  받은 사람: 열어서 N-dir 를 응용 프로그램 폴더로 끌어다 놓고, 처음 한 번은 시스템 설정 > 개인정보 보호 및 보안 > [그래도 열기]')


def main():
    if not (WIN or MAC):
        sys.exit('윈도우나 맥에서 실행해야 합니다.')
    for f in (SRC, ICON):
        if not f.exists():
            sys.exit(f'파일이 없습니다: {f}')
    run(sys.executable, '-m', 'pip', 'install', '-q', '--disable-pip-version-check', 'pyinstaller')
    try:
        import PySide6  # noqa: F401
    except ImportError:
        run(sys.executable, '-m', 'pip', 'install', '-q', '--disable-pip-version-check', 'PySide6-Essentials')
    OUT.mkdir(exist_ok=True)
    ver, today = version(), dt.date.today().strftime('%Y%m%d')
    build_windows(ver, today) if WIN else build_mac(ver, today)


if __name__ == '__main__':
    main()
