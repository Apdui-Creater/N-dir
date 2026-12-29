# N-dir

탐색창을 원하는 만큼, 원하는 모양으로 이어 붙여 쓰는 파일 탐색기입니다. 무료이며 광고가 없습니다.

**내려받기: https://apdui-creater.github.io/N-dir/**

- 윈도우 10/11: 설치 파일(`N-dir_Setup.exe`)
- 맥: 디스크 이미지(`N-dir_mac_intel.dmg`) — Intel용이며 애플 실리콘에서는 Rosetta 로 실행됩니다
- 설치 없이 쓰는 윈도우용: `N-dir_windows.zip`
- 모든 버전: [Releases](../../releases)

## 주요 기능

- 탐색창을 위·아래·왼쪽·오른쪽으로 계속 붙이고, 끌어서 옮기거나 자리 바꾸기
- 날짜별 묶음 없이 고른 순서대로만 정렬 (폴더를 옮겨도 유지)
- 창 배치·폴더·탭·정렬을 다음 실행 때 그대로 복원, 배치 저장
- 탭, 찾기, 필터, 폴더 크기 계산, 즐겨찾기
- 파일 이름 실시간 검색(초성·한영 오타 인식), 폴더 비교, 중복 파일 찾기, 저장 공간 분석
- 미리보기, ZIP 안 보기, 큰 아이콘 보기, 확장자별 글자색, 이름 일괄 바꾸기

## 버전

현재 배포판은 **3.1** 입니다. 3.0 부터는 Rust 로 새로 만든 프로그램이며(실행 파일 하나), 이 저장소의 소스(`src`, `Cargo.toml`)가 그 기준입니다. 2.x(파이썬판)는 더 이상 고치지 않고, 이전 릴리스 파일만 [Releases](../../releases) 에 남아 있습니다.

- 빌드: `cargo build --release` / 시험: `cargo test`
- 배포 파일은 `.github/workflows/release.yml` 이 만들어 Releases 에 올립니다. 버전은 `Cargo.toml` 의 `version` 한 곳에서 정합니다.

## 문의

오류 보고·개선 제안: ndir.supply@gmail.com

## 사용 조건

소스 코드는 읽어 볼 수 있게만 공개한 것이며 오픈소스가 아닙니다. 허락 없이 복사하거나 고치거나 다시 배포할 수 없습니다. 자세한 것은 [LICENSE.md](LICENSE.md)에 있습니다.

N-dir 3.x 는 egui / eframe 등 MIT · Apache-2.0 계열 라이선스의 오픈소스 소프트웨어를 사용합니다. 전체 목록과 라이선스·저작권 고지 원문은 [`licenses/THIRD-PARTY-NOTICES.txt`](licenses/THIRD-PARTY-NOTICES.txt) 와 프로그램의 '정보 → 오픈소스 라이선스' 에 있습니다. 이전 2.x 버전이 쓰던 Qt for Python(PySide6, LGPL v3) 의 고지와 라이선스 전문은 [`licenses/2.x`](licenses/2.x) 폴더에 있습니다.
