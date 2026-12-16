# -*- coding: utf-8 -*-
"""N-dir — 탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램 (Q-Dir 대체)

특징
  · 탐색창 나누기: 아무 창에서나 '오른쪽에 붙이기 / 아래에 붙이기' → 개수·모양 제한 없이 계속 나눌 수 있음
    배치는 이름을 붙여 저장·불러오기, 종료할 때의 배치와 폴더는 다음 실행 때 그대로 복원
  · 정렬: 윈도우에 맡기지 않고 이 프로그램이 직접 정렬. 그룹(오늘/어제/지난주 …) 묶음이 아예 없음
    폴더가 항상 먼저, 그다음 고른 열(이름·크기·종류·수정한 날짜) 순서. 이름은 숫자를 수로 비교(2 < 10)
    정렬 기준은 창(탭)마다 기억되고 폴더를 옮겨도 바뀌지 않음
  · 탭, 주소창, 뒤로/앞으로/위로, 폴더 트리, 이름 필터, 즐겨찾기, 확장자별 글자색
  · 복사·잘라내기·붙여넣기·끌어다 놓기(윈도우 탐색기와 서로 호환), 이름 바꾸기, 새 폴더, 삭제(휴지통)
실행
  pythonw ib_explorer.pyw            ← 실행(검은 창 없음)
  python  ib_explorer.pyw --shortcut ← 바탕화면·시작 메뉴에 'N-dir' 바로가기 만들기(윈도우 검색에 나오게 됨)
설정 파일: 같은 폴더의 settings.json (즐겨찾기·배치·색상). 오류 기록: error.log
"""
import ctypes
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
import traceback
from pathlib import Path

from PySide6 import QtCore, QtGui, QtWidgets
from PySide6.QtCore import Qt

WIN = sys.platform == 'win32'
MAC = sys.platform == 'darwin'
FROZEN = bool(getattr(sys, 'frozen', False))                      # 배포용 실행 파일(N-dir.exe)로 묶인 상태인지
HERE = Path(sys.executable).resolve().parent if FROZEN else Path(__file__).resolve().parent
if not FROZEN:
    DATA = HERE                                                # 설정·오류 기록 위치: 코드로 실행할 때는 같은 폴더
elif MAC:
    DATA = Path.home() / 'Library' / 'Application Support' / 'N-dir'
else:
    DATA = Path(os.environ.get('APPDATA') or HERE) / 'N-dir'   # 배포판(윈도우)은 사용자별 AppData
SETTINGS = DATA / 'settings.json'
RES = Path(getattr(sys, '_MEIPASS', HERE))                        # 아이콘 등 함께 묶인 파일 위치
ICON = RES / 'ndir.ico'
ICON_PNG = RES / 'ndir.png'
LICDIR = RES / 'licenses'                                       # 오픈소스 라이선스 고지·전문
APP = 'N-dir'
VERSION = '2.5'
CONTACT = 'ndir.supply@gmail.com'                              # 오류 보고·개선 제안을 받는 곳
GREEN, DARK, PALE = '#009178', '#004E42', '#D7EDE6'
COLS = ['이름', '크기', '종류', '수정한 날짜']
# 수정한 날짜 열을 누를 때의 순서 (내림차순 여부, 폴더·파일 섞기 여부)
DATE_STEPS = [(True, False), (True, True), (False, False), (False, True)]   # 최근순·폴더 먼저 → 최근순·전체 → 오래된순·폴더 먼저 → 오래된순·전체
COL_ORDER = [0, 3, 2, 1]                                       # 화면에 보이는 열 순서: 이름 > 수정한 날짜 > 종류 > 크기
PC = '내 PC'                                                   # 드라이브 목록을 보여 주는 가상 위치
ORANGE = '#F28B00'
EDGE_ZONE = 34                                                 # 화면 바깥 가장자리에서 이만큼(픽셀) 안에 놓으면 '전체 끝에 길게 붙이기'
PANE_MIME = 'application/x-ndir-pane'                         # 탐색창을 끌어 옮길 때의 표식
DROPFX = 'application/x-qt-windows-mime;value="Preferred DropEffect"'
BASE_PT = 13 if MAC else 9                                      # 기본 글자 크기(맥은 화면 글자가 원래 큼)
DEFAULTS = {
    'ver': 2, 'statusbar': True, 'ontop': False, 'start': 'last', 'font_pt': BASE_PT, 'use_colors': True, 'hide_cols': [], 'favorites': [], 'show_hidden': False, 'tree': True, 'layouts': {}, 'layout': None, 'geometry': None,
    'col_widths': [300, 90, 100, 130],
    'ext_colors': {'.xlsx': '#1D6F42', '.xlsm': '#1D6F42', '.xls': '#1D6F42', '.csv': '#1D6F42',
                   '.docx': '#2B579A', '.doc': '#2B579A', '.hwp': '#2B579A', '.hwpx': '#2B579A',
                   '.pptx': '#C43E1C', '.ppt': '#C43E1C', '.pdf': '#B30B00',
                   '.zip': '#8A6D00', '.7z': '#8A6D00', '.py': '#6A3FA0', '.pyw': '#6A3FA0'},
}


# ---------------------------------------------------------------- 설정
def load_settings():
    s = json.loads(json.dumps(DEFAULTS))
    try:
        old = json.loads(SETTINGS.read_text(encoding='utf-8'))
        if old.get('ver', 1) < 2:                                  # 2판부터 기본 배치가 4창 → 예전에 저장된 시작 배치는 한 번 비움
            old['layout'] = None
        old['ver'] = 2
        s.update(old)
    except (OSError, ValueError):
        pass
    return s


def save_settings(s):
    tmp = SETTINGS.with_suffix('.tmp')
    try:
        DATA.mkdir(parents=True, exist_ok=True)
        tmp.write_text(json.dumps(s, ensure_ascii=False, indent=1), encoding='utf-8')
        os.replace(tmp, SETTINGS)
    except OSError:
        pass


# ---------------------------------------------------------------- 정렬 (윈도우와 무관하게 직접 계산)
_NUM = re.compile(r'(\d+)')


def natural_key(name):
    """이름 비교 열쇠: 대소문자 무시, 숫자는 수로 비교(2 < 10). 기호 → 숫자 → 글자 순"""
    key = []
    for p in _NUM.split(name.casefold()):
        if not p:
            continue
        if p.isdigit():
            key.append((1, int(p), ''))
        else:
            key.append((2 if p[0].isalnum() else 0, 0, p))
    return key


class Entry:
    __slots__ = ('name', 'path', 'is_dir', 'size', 'mtime', 'ext', 'info', 'nk')

    def __init__(self, name, path, is_dir, size, mtime):
        self.name, self.path, self.is_dir, self.size, self.mtime = name, path, is_dir, size, mtime
        self.ext = '' if is_dir else os.path.splitext(name)[1].lower()
        self.info = ''
        self.nk = natural_key(name)                                # 이름 비교 열쇠(정렬할 때마다 다시 만들지 않도록 한 번만 계산)


def scan(path, show_hidden=False):
    out = []
    with os.scandir(path) as it:
        for e in it:
            try:
                is_dir = e.is_dir()
                st = e.stat()
                attr = getattr(st, 'st_file_attributes', 0)
                size, mtime = (0 if is_dir else st.st_size), st.st_mtime
            except OSError:
                is_dir, attr, size, mtime = False, 0, 0, 0
            hidden = bool(attr & 2) or (not WIN and e.name.startswith('.'))
            if hidden and not show_hidden:
                continue
            out.append(Entry(e.name, e.path, is_dir, size, mtime))
    return out


def scan_pc():
    """'내 PC': 드라이브 목록"""
    out, seen = [], set()
    for v in QtCore.QStorageInfo.mountedVolumes():
        root = os.path.normpath(v.rootPath())
        if not v.isValid() or not v.isReady() or root in seen or (not WIN and v.bytesTotal() <= 0):
            continue
        if MAC and not (root == '/' or root.startswith('/Volumes/')):   # 맥의 시스템 내부 볼륨은 숨김
            continue
        seen.add(root)
        e = Entry(f"{v.name() or '로컬 디스크'} ({root.rstrip(os.sep) or root})", root, True, v.bytesTotal(), 0)
        e.info = f'{v.bytesAvailable() / 2**30:,.0f}GB 사용 가능 / {v.bytesTotal() / 2**30:,.0f}GB'
        out.append(e)
    return out


def sort_entries(entries, col=0, desc=False, dirs_first=None):
    """고른 열 → (같으면) 이름 순. 그룹 묶음 없음. 결과는 항상 같은 순서
    폴더를 파일보다 먼저 둘지(dirs_first): 정하지 않으면 이름·종류·크기순일 때는 먼저, 수정한 날짜순일 때는 폴더·파일을 섞어 날짜대로만"""
    keys = {0: lambda e: e.nk, 1: lambda e: e.size,
            2: lambda e: e.ext, 3: lambda e: e.mtime}
    out = sorted(entries, key=lambda e: e.nk)
    if col != 0:
        out.sort(key=keys[col], reverse=desc)
    elif desc:
        out.reverse()
    if (col != 3) if dirs_first is None else dirs_first:
        out.sort(key=lambda e: not e.is_dir)
    return out


def dir_size(path, alive=lambda: True):
    """폴더 안 파일 크기 합계(하위 폴더 포함). alive() 가 False 가 되면 중간에 그만둠"""
    total, stack = 0, [path]
    while stack and alive():
        try:
            with os.scandir(stack.pop()) as it:
                for e in it:
                    try:
                        if e.is_dir(follow_symlinks=False):
                            stack.append(e.path)
                        else:
                            total += e.stat(follow_symlinks=False).st_size
                    except OSError:
                        pass
        except OSError:
            pass
    return total


def match_filter(name, text):
    if not text:
        return True
    t, n = text.casefold(), name.casefold()
    if any(c in t for c in '*?'):
        return any(fnmatch.fnmatchcase(n, p.strip()) for p in t.split(';') if p.strip())
    return all(w in n for w in t.split())


def kind_text(e):
    """'종류' 열에 보이는 글자"""
    if e.info:
        return '드라이브'
    if e.is_dir:
        return '파일 폴더'
    return (e.ext[1:].upper() + ' 파일') if e.ext else '파일'


def fmt_size(n):
    return f'{(n + 1023) // 1024:,}KB'


# ---------------------------------------------------------------- 파일 작업 (윈도우 기본 대화상자·휴지통·실행취소 사용)
FO_MOVE, FO_COPY, FO_DELETE = 1, 2, 3
FOF_RENAMEONCOLLISION, FOF_ALLOWUNDO, FOF_NOCONFIRMMKDIR = 0x8, 0x40, 0x200


def shell_op(func, srcs, dst=None, flags=FOF_ALLOWUNDO, hwnd=0):
    """복사·이동·삭제. 윈도우에서는 탐색기와 같은 진행창·덮어쓰기 확인·휴지통을 그대로 씀 → 오류 문구(없으면 '')"""
    srcs = [os.path.normpath(s) for s in srcs]
    if WIN:
        from ctypes import wintypes

        class OP(ctypes.Structure):
            _fields_ = [('hwnd', wintypes.HWND), ('wFunc', wintypes.UINT), ('pFrom', ctypes.c_void_p), ('pTo', ctypes.c_void_p),
                        ('fFlags', ctypes.c_uint16), ('fAborted', wintypes.BOOL), ('hMap', ctypes.c_void_p), ('title', ctypes.c_void_p)]
        frm = ctypes.create_unicode_buffer('\0'.join(srcs) + '\0')
        to = ctypes.create_unicode_buffer(os.path.normpath(dst) + '\0') if dst else None
        op = OP(hwnd, func, ctypes.addressof(frm), ctypes.addressof(to) if to else None, flags, 0, None, None)
        ctypes.windll.ole32.CoInitialize(None)
        rc = ctypes.windll.shell32.SHFileOperationW(ctypes.byref(op))
        return '' if rc == 0 or op.fAborted or rc in (0x4C7, 0x75) else f'작업 실패(코드 {rc:#x})'
    try:                                                           # 맥·리눅스: 삭제는 휴지통으로, 같은 이름이 있으면 덮어쓰지 않고 새 이름으로
        for s in srcs:
            if func == FO_DELETE:
                if flags & FOF_ALLOWUNDO:
                    if not QtCore.QFile.moveToTrash(s):
                        return f'휴지통으로 옮기지 못했습니다: {s}'
                else:
                    shutil.rmtree(s) if os.path.isdir(s) and not os.path.islink(s) else os.remove(s)
                continue
            stem, ext = os.path.splitext(os.path.basename(s))
            t, n = os.path.join(dst, os.path.basename(s)), 1
            while os.path.lexists(t):
                t, n = os.path.join(dst, f"{stem} - 복사본{'' if n == 1 else f' ({n})'}{ext}"), n + 1
            if func == FO_MOVE:
                shutil.move(s, t)
            else:
                shutil.copytree(s, t, symlinks=True) if os.path.isdir(s) and not os.path.islink(s) else shutil.copy2(s, t, follow_symlinks=False)
        return ''
    except OSError as e:
        return str(e)


def native_menu(hwnd, paths, gpos):
    """윈도우 기본 우클릭 메뉴(pywin32 필요). 띄웠으면 True"""
    try:
        import win32con
        import win32gui
        from win32com.shell import shell, shellcon
    except ImportError:
        return False
    folder = os.path.dirname(paths[0])
    desktop = shell.SHGetDesktopFolder()
    _, pidl, _ = desktop.ParseDisplayName(hwnd, None, folder)
    sf = desktop.BindToObject(pidl, None, shell.IID_IShellFolder)
    pidls = [sf.ParseDisplayName(hwnd, None, os.path.basename(p))[1] for p in paths]
    _, cm = sf.GetUIObjectOf(hwnd, pidls, shell.IID_IContextMenu, 0)
    menu = win32gui.CreatePopupMenu()
    try:
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, shellcon.CMF_NORMAL | shellcon.CMF_EXPLORE)
        cmd = win32gui.TrackPopupMenu(menu, win32con.TPM_LEFTALIGN | win32con.TPM_RETURNCMD | win32con.TPM_RIGHTBUTTON,
                                      gpos.x(), gpos.y(), 0, hwnd, None)
        if cmd:
            cm.InvokeCommand((0, hwnd, cmd - 1, None, folder, win32con.SW_SHOWNORMAL, 0, None))
    finally:
        win32gui.DestroyMenu(menu)
    return True


def link_target(path):
    """바로가기(.lnk)가 가리키는 곳. 알 수 없으면 ''"""
    target = QtCore.QFileInfo(path).symLinkTarget()
    if not target and WIN and path.lower().endswith('.lnk'):
        try:
            import pythoncom
            from win32com.shell import shell
            link = pythoncom.CoCreateInstance(shell.CLSID_ShellLink, None, pythoncom.CLSCTX_INPROC_SERVER, shell.IID_IShellLink)
            link.QueryInterface(pythoncom.IID_IPersistFile).Load(path)
            target = link.GetPath(shell.SLGP_RAWPATH)[0]
        except Exception:
            target = ''
    return os.path.normpath(os.path.expandvars(target)) if target else ''


def open_path(path, parent=None):
    try:
        if WIN:
            os.startfile(path)
        else:
            subprocess.Popen(['open' if MAC else 'xdg-open', path])
    except OSError as e:
        QtWidgets.QMessageBox.warning(parent, APP, f'열 수 없습니다.\n{path}\n\n{e}')


# ---------------------------------------------------------------- 목록 모델
ICON_CACHE, ICON_PROVIDER = {}, None
OP_LOCK = threading.Lock()


class FileModel(QtCore.QAbstractTableModel):
    def __init__(self, cfg, parent=None):
        super().__init__(parent)
        self.cfg, self.path, self.all, self.rows = cfg, '', [], []
        self.col, self.desc, self.filter = 0, False, ''
        self.mix = False                                           # 수정한 날짜순일 때 폴더·파일을 섞을지(False 면 폴더를 맨 위에)
        self.dsize = {}                                            # 폴더 크기 계산 결과 {경로: 바이트}
        self.error = ''

    def load(self, path=None):
        if path is not None:
            self.path = path
        try:
            self.all, self.error = (scan_pc() if self.path == PC else scan(self.path, self.cfg['show_hidden'])), ''
        except OSError as e:
            self.all, self.error = [], f'{type(e).__name__}: {e.strerror or e}'
        self.apply()

    def apply(self):
        for e in self.all:                                         # 계산해 둔 폴더 크기가 있으면 반영(크기순 정렬에도 쓰임)
            if e.is_dir and e.path in self.dsize:
                e.size = self.dsize[e.path]
        self.beginResetModel()
        self.rows = sort_entries([e for e in self.all if match_filter(e.name, self.filter)], self.col, self.desc,
                                 not self.mix if self.col == 3 else True)
        self.endResetModel()
        self.headerDataChanged.emit(Qt.Horizontal, 0, len(COLS) - 1)

    def rowCount(self, parent=QtCore.QModelIndex()):
        return 0 if parent.isValid() else len(self.rows)

    def columnCount(self, parent=QtCore.QModelIndex()):
        return len(COLS)

    def headerData(self, sec, orient, role=Qt.DisplayRole):
        if orient == Qt.Horizontal and role == Qt.DisplayRole:
            if sec == 3 and self.col == 3:                       # 날짜순일 때는 지금 방식(폴더 먼저/전체)을 제목에 표시
                return COLS[3] + (' · 전체' if self.mix else ' · 폴더 먼저')
            return COLS[sec]
        if orient == Qt.Horizontal and role == Qt.TextAlignmentRole:
            return int(Qt.AlignLeft | Qt.AlignVCenter)
        return None

    def icon(self, e):
        # 종류(확장자)별로 한 번만 만들어 모든 창·탭이 함께 씀. 파일마다 그림이 다른 종류(.exe 등)만 파일별로
        special = e.ext in ('.exe', '.lnk', '.ico', '.url', '.app') or e.info
        key = e.path if special else ('dir' if e.is_dir else e.ext)
        ic = ICON_CACHE.get(key)
        if ic is None:
            global ICON_PROVIDER
            if ICON_PROVIDER is None:
                ICON_PROVIDER = QtWidgets.QFileIconProvider()
            if len(ICON_CACHE) > 3000:                             # 끝없이 늘지 않게
                ICON_CACHE.clear()
            ic = ICON_CACHE[key] = ICON_PROVIDER.icon(QtCore.QFileInfo(e.path))
        return ic

    def data(self, idx, role=Qt.DisplayRole):
        if not idx.isValid():
            return None
        e, c = self.rows[idx.row()], idx.column()
        if role == Qt.DisplayRole:
            if c == 0:
                return e.name
            if c == 1:
                return e.info if e.info else (fmt_size(e.size) if (not e.is_dir or e.path in self.dsize) else '')
            if c == 2:
                return kind_text(e)
            return time.strftime('%Y-%m-%d %H:%M', time.localtime(e.mtime)) if e.mtime else ''
        if role == Qt.EditRole and c == 0:
            return e.name
        if role == Qt.DecorationRole and c == 0:
            return self.icon(e)
        if role == Qt.TextAlignmentRole and c == 1:
            return int(Qt.AlignRight | Qt.AlignVCenter)
        if role == Qt.ForegroundRole and not e.is_dir:
            col = self.cfg['ext_colors'].get(e.ext) if self.cfg.get('use_colors', True) else None
            return QtGui.QBrush(QtGui.QColor(col)) if col else None
        if role == Qt.ToolTipRole and c == 0:
            return e.name
        return None

    def flags(self, idx):
        if self.path == PC:
            return Qt.ItemIsEnabled | Qt.ItemIsSelectable
        f = Qt.ItemIsEnabled | Qt.ItemIsSelectable | Qt.ItemIsDragEnabled
        if idx.isValid() and idx.column() == 0:
            f |= Qt.ItemIsEditable
        return f

    def setData(self, idx, value, role=Qt.EditRole):
        e, new = self.rows[idx.row()], str(value).strip()
        if role != Qt.EditRole or not new or new == e.name:
            return False
        if re.search(r'[\\/:*?"<>|]', new):
            QtWidgets.QMessageBox.warning(None, APP, '파일 이름에 다음 문자는 쓸 수 없습니다.\n\\ / : * ? " < > |')
            return False
        target = os.path.join(self.path, new)
        if os.path.exists(target) and new.casefold() != e.name.casefold():
            QtWidgets.QMessageBox.warning(None, APP, f'같은 이름이 이미 있습니다.\n{new}')
            return False
        try:
            os.rename(e.path, target)
        except OSError as ex:
            QtWidgets.QMessageBox.warning(None, APP, f'이름을 바꿀 수 없습니다.\n{ex}')
            return False
        self.renamed = new
        QtCore.QTimer.singleShot(0, self.after_rename)
        return True

    def after_rename(self):
        view = self.parent()
        view.reload(select=[getattr(self, 'renamed', '')])

    def mimeTypes(self):
        return ['text/uri-list']

    def mimeData(self, idxs):
        m = QtCore.QMimeData()
        m.setUrls([QtCore.QUrl.fromLocalFile(self.rows[r].path) for r in sorted({i.row() for i in idxs})])
        return m

    def supportedDragActions(self):
        return Qt.CopyAction | Qt.MoveAction


class NameDelegate(QtWidgets.QStyledItemDelegate):
    """이름 바꾸기: 확장자를 뺀 부분만 선택된 상태로 시작"""

    def setEditorData(self, editor, idx):
        super().setEditorData(editor, idx)
        name = idx.data(Qt.EditRole) or ''
        stem = os.path.splitext(name)[0] if '.' in name[1:] else name
        QtCore.QTimer.singleShot(0, lambda: editor.setSelection(0, len(stem)))


# ---------------------------------------------------------------- 목록 화면(탭 하나)
class FileView(QtWidgets.QTreeView):
    navigated = QtCore.Signal()                                  # 폴더·목록이 바뀜(주소·탭 이름 등 전부 갱신)
    picked = QtCore.Signal()                                     # 선택만 바뀜(상태 글자만 갱신 — 자주 일어나므로 가볍게)
    sized = QtCore.Signal(str, object)

    def __init__(self, main, path, load=True):
        super().__init__()
        self.main, self.cfg = main, main.cfg
        self.pending = None                                        # 아직 읽지 않은 폴더(보이지 않는 탭은 처음 볼 때 읽음)
        self.model_ = FileModel(self.cfg, self)
        self.setModel(self.model_)
        self.history, self.hpos = [], -1
        self.setRootIsDecorated(False); self.setItemsExpandable(False); self.setUniformRowHeights(True)
        self.setSelectionMode(self.SelectionMode.ExtendedSelection)
        self.setSelectionBehavior(self.SelectionBehavior.SelectRows)
        self.setAllColumnsShowFocus(True)
        self.setEditTriggers(self.EditTrigger.EditKeyPressed)
        self.setItemDelegateForColumn(0, NameDelegate(self))
        self.setDragEnabled(True); self.setAcceptDrops(True); self.setDropIndicatorShown(True)
        self.setDragDropMode(self.DragDropMode.DragDrop)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.customContextMenuRequested.connect(self.context_menu)
        self.activated.connect(lambda i: self.open_index(i))
        h = self.header()
        h.setSectionsClickable(True); h.setSortIndicatorShown(True); h.setStretchLastSection(True)
        h.sectionClicked.connect(self.header_clicked)
        for pos, logical in enumerate(COL_ORDER):                 # 열 순서 배치(마지막 열 '크기'는 남는 폭을 채움)
            h.moveSection(h.visualIndex(logical), pos)
        for i, w in enumerate(self.cfg['col_widths'][:4]):
            self.setColumnWidth(i, w)
        h.sectionResized.connect(self.remember_widths)
        self.watcher = QtCore.QFileSystemWatcher(self)
        self.watcher.directoryChanged.connect(lambda _p: self.timer.start())
        self.timer = QtCore.QTimer(self, singleShot=True, interval=400)
        self.timer.timeout.connect(self.auto_reload)
        self.selectionModel().selectionChanged.connect(lambda *_: self.picked.emit())
        self.size_job = 0
        self.size_timer = QtCore.QTimer(self, singleShot=True, interval=300)
        self.size_timer.timeout.connect(lambda: self.set_sort())
        self.sized.connect(self.on_sized)
        self.apply_cols()
        if load:
            self.go(path)
        else:                                                      # 시작을 가볍게: 지금 보이는 탭만 바로 읽음
            self.pending = self.model_.path = self.clean(path)
            self.history, self.hpos = [self.pending], 0

    def showEvent(self, ev):
        super().showEvent(ev)
        if self.pending is not None:
            self.go(self.pending, record=False)

    def auto_reload(self):
        """폴더 내용이 바뀌어 자동으로 다시 읽기. 이름을 바꾸는 중이면 끝날 때까지 미룸(입력이 날아가지 않게)"""
        if self.state() == self.State.EditingState:
            return self.timer.start()
        if self.pending is None:
            self.reload()

    @staticmethod
    def clean(path):
        path = path.strip().strip('"')
        if path in ('', PC, '내PC'):
            return PC
        return os.path.abspath(os.path.expanduser(os.path.expandvars(path)))

    # ---- 이동
    @property
    def path(self):
        return self.model_.path

    def go(self, path, record=True, select=None):
        path, self.pending = self.clean(path), None
        if os.path.isfile(path):
            path, select = os.path.dirname(path), [os.path.basename(path)]
        while path != PC and not os.path.isdir(path):                             # 없어진 폴더면 남아 있는 상위 폴더로
            up = os.path.dirname(path)
            if up == path:
                path = PC
                break
            path = up
        if record and (self.hpos < 0 or self.history[self.hpos] != path):
            self.history = self.history[:self.hpos + 1] + [path]
            self.hpos = len(self.history) - 1
        self.size_job += 1                                         # 진행 중인 폴더 크기 계산은 중단
        if self.watcher.directories():
            self.watcher.removePaths(self.watcher.directories())
        self.model_.filter = ''
        self.model_.load(path)
        if os.path.isdir(path):
            self.watcher.addPath(path)
        self.show_sort()
        self.scrollToTop()
        if select:
            self.select_names(select)
        self.navigated.emit()

    def back(self):
        if self.hpos > 0:
            prev = self.path
            self.hpos -= 1
            self.go(self.history[self.hpos], record=False, select=[os.path.basename(prev)])

    def forward(self):
        if self.hpos < len(self.history) - 1:
            self.hpos += 1
            self.go(self.history[self.hpos], record=False)

    def up(self):
        if self.path == PC:
            return
        parent = os.path.dirname(self.path)
        if parent != self.path:
            self.go(parent, select=[os.path.basename(self.path)])
        else:                                                      # 드라이브 맨 위에서는 '내 PC'로
            self.go(PC)

    def reload(self, select=None):
        if self.pending is not None:                               # 아직 한 번도 보지 않은 탭은 볼 때 읽음
            return
        if self.path != PC and not os.path.isdir(self.path):
            return self.go(self.path)
        keep = select or [e.name for e in self.selected()]
        pos = self.verticalScrollBar().value()
        self.model_.load()
        self.select_names(keep, scroll=bool(select))
        if not select:
            self.verticalScrollBar().setValue(pos)
        self.navigated.emit()

    def select_names(self, names, scroll=True):
        """이름으로 다시 선택. 한꺼번에 선택해 신호가 한 번만 나가게 함(항목마다 따로 선택하면 그때마다 화면 갱신이 일어남)"""
        want, sm, m = set(names), self.selectionModel(), self.model_
        sel, first, start = QtCore.QItemSelection(), None, None
        if want:
            n = len(m.rows)
            for r in range(n + 1):
                hit = r < n and m.rows[r].name in want
                if hit and start is None:
                    start = r
                elif not hit and start is not None:                # 이어진 줄은 한 덩어리로
                    sel.select(m.index(start, 0), m.index(r - 1, 0))
                    first = first or m.index(start, 0)
                    start = None
        sm.select(sel, sm.SelectionFlag.ClearAndSelect | sm.SelectionFlag.Rows)
        if first:
            sm.setCurrentIndex(first, sm.SelectionFlag.NoUpdate)
            if scroll:
                self.scrollTo(first)

    def selected(self):
        return [self.model_.rows[r] for r in sorted({i.row() for i in self.selectionModel().selectedRows()})]

    # ---- 정렬
    def header_clicked(self, col):
        m = self.model_
        if col == 3:                                               # 수정한 날짜: 누를 때마다 4가지를 차례로
            steps = DATE_STEPS
            i = steps.index((m.desc, m.mix)) + 1 if m.col == 3 and (m.desc, m.mix) in steps else 0
            m.col, (m.desc, m.mix) = 3, steps[i % len(steps)]
        else:
            m.col, m.desc = col, (not m.desc if m.col == col else col == 1)   # 크기는 큰 것부터
        keep = [e.name for e in self.selected()]
        m.apply(); self.select_names(keep, scroll=False); self.show_sort()

    def set_sort(self, col=None, desc=None, mix=None):
        m = self.model_
        m.col, m.desc, m.mix = (m.col if col is None else col), (m.desc if desc is None else desc), (m.mix if mix is None else bool(mix))
        keep = [e.name for e in self.selected()]
        m.apply(); self.select_names(keep, scroll=False); self.show_sort()

    def apply_cols(self):
        for c in (1, 2, 3):
            self.setColumnHidden(c, c in self.cfg.get('hide_cols', []))

    def calc_sizes(self):
        """이 창에 보이는 폴더들의 크기를 뒤에서 계산해 '크기' 열에 채움(다른 폴더로 가면 중단)"""
        if self.path == PC:
            return
        self.size_job += 1
        job, dirs = self.size_job, [e.path for e in self.model_.rows if e.is_dir]

        def work():
            for d in dirs:
                if job != self.size_job:
                    return
                n = dir_size(d, lambda: job == self.size_job)
                if job == self.size_job:
                    try:
                        self.sized.emit(d, n)
                    except RuntimeError:                           # 계산 중에 탭이 닫힘
                        return
        threading.Thread(target=work, daemon=True).start()

    def on_sized(self, path, n):
        self.model_.dsize[path] = n
        self.size_timer.start()

    def invert_selection(self):
        sm, m = self.selectionModel(), self.model_
        sel = QtCore.QItemSelection(m.index(0, 0), m.index(max(m.rowCount() - 1, 0), 0)) if m.rowCount() else QtCore.QItemSelection()
        sm.select(sel, sm.SelectionFlag.Toggle | sm.SelectionFlag.Rows)

    def new_file(self, name='새 텍스트 문서.txt'):
        if self.path == PC:
            return
        stem, ext = os.path.splitext(name)
        cand, n = name, 2
        while os.path.exists(os.path.join(self.path, cand)):
            cand, n = f'{stem} ({n}){ext}', n + 1
        try:
            open(os.path.join(self.path, cand), 'x').close()
        except OSError as e:
            return QtWidgets.QMessageBox.warning(self, APP, f'파일을 만들 수 없습니다.\n{e}')
        self.reload(select=[cand]); self.rename()

    def terminal(self):
        if self.path == PC:
            return
        if MAC:
            subprocess.Popen(['open', '-a', 'Terminal', self.path])
        if not WIN:
            return
        try:
            subprocess.Popen(['wt.exe', '-d', self.path])
        except OSError:                                            # 윈도우 터미널이 없으면 명령 프롬프트
            subprocess.Popen(['cmd.exe'], cwd=self.path, creationflags=0x10)

    def sort_state(self):
        return [self.model_.col, self.model_.desc, self.model_.mix]

    def show_sort(self):
        self.header().setSortIndicator(self.model_.col, Qt.DescendingOrder if self.model_.desc else Qt.AscendingOrder)

    def remember_widths(self, *_):
        self.cfg['col_widths'] = [self.columnWidth(i) or self.cfg['col_widths'][i] for i in range(4)]

    def set_filter(self, text):
        self.model_.filter = text.strip()
        self.model_.apply()
        self.navigated.emit()

    # ---- 열기·파일 작업
    def open_index(self, idx):
        if idx.isValid():
            self.open_entry(self.model_.rows[idx.row()])

    def open_entry(self, e):
        """폴더면 이 창에서 열고, 폴더를 가리키는 바로가기(.lnk)도 이 창에서 그 폴더를 엶. 그 밖의 파일은 연결 프로그램으로"""
        if e.is_dir:
            return self.go(e.path)
        if e.ext == '.lnk' or os.path.islink(e.path):
            target = link_target(e.path)
            if target and os.path.isdir(target):
                return self.go(target)
        open_path(e.path, self)

    def run_op(self, func, srcs, dst=None, flags=FOF_ALLOWUNDO):
        if srcs:
            self.main.run_op(func, srcs, dst, flags)

    def copy(self, cut=False):
        sel = self.selected()
        if not sel or self.path == PC:
            return
        m = QtCore.QMimeData()
        m.setUrls([QtCore.QUrl.fromLocalFile(e.path) for e in sel])
        m.setData(DROPFX, (2 if cut else 5).to_bytes(4, 'little'))
        QtWidgets.QApplication.clipboard().setMimeData(m)
        self.main.cut_paths = {e.path for e in sel} if cut else set()   # 윈도우가 아닌 곳에서는 '잘라내기' 표시가 클립보드에 안 남으므로 따로 기억

    def paste(self):
        m = QtWidgets.QApplication.clipboard().mimeData()
        srcs = [u.toLocalFile() for u in m.urls() if u.isLocalFile()] if m and m.hasUrls() else []
        if not srcs or self.path == PC:
            return
        fx = bytes(m.data(DROPFX)) if m.hasFormat(DROPFX) else b''
        move = (bool(fx) and int.from_bytes(fx[:4], 'little') & 2) if WIN else (bool(self.main.cut_paths) and set(srcs) == self.main.cut_paths)
        same = all(os.path.normcase(os.path.dirname(s)) == os.path.normcase(self.path) for s in srcs)
        if move and same:
            return
        self.run_op(FO_MOVE if move else FO_COPY, srcs, self.path,
                    FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | (FOF_RENAMEONCOLLISION if same else 0))
        if move:
            QtWidgets.QApplication.clipboard().clear(); self.main.cut_paths = set()

    def delete(self, permanent=False):
        sel = self.selected()
        if not sel or self.path == PC:
            return
        if not WIN:
            msg = f'{len(sel)}개 항목을 완전히 삭제할까요?\n되돌릴 수 없습니다.' if permanent else f'{len(sel)}개 항목을 휴지통으로 옮길까요?'
            if QtWidgets.QMessageBox.question(self, APP, msg) != QtWidgets.QMessageBox.Yes:
                return
        self.run_op(FO_DELETE, [e.path for e in sel], None, 0 if permanent else FOF_ALLOWUNDO)

    def folder_of(self, e):
        """항목이 폴더(또는 폴더 바로가기)면 그 폴더 경로, 아니면 ''"""
        target = e.path if e.is_dir else (link_target(e.path) if e.ext == '.lnk' else '')
        return target if target and os.path.isdir(target) else ''

    def open_in_explorer(self):
        """고른 폴더를 윈도우 기본 탐색기의 새 창으로 엶(여러 개면 5개까지). 폴더를 고르지 않았으면 지금 폴더를 엶"""
        targets = [t for t in (self.folder_of(e) for e in self.selected()) if t][:5]
        if not targets and self.path != PC:
            targets = [self.path]
        self.opened = targets                                      # (시험용 기록)
        for t in targets:
            if WIN:
                subprocess.Popen(['explorer.exe', os.path.normpath(t)])
            elif MAC:
                subprocess.Popen(['open', t])

    def send_to(self, move=False):
        """고른 항목을 다른 폴더로 복사·이동: 대상 폴더를 고르는 창을 띄움"""
        sel = self.selected()
        if not sel or self.path == PC:
            return
        dst = QtWidgets.QFileDialog.getExistingDirectory(self, f"{len(sel)}개 항목을 {'이동' if move else '복사'}할 폴더 고르기", self.path)
        if dst and os.path.normcase(os.path.normpath(dst)) != os.path.normcase(self.path):
            self.run_op(FO_MOVE if move else FO_COPY, [e.path for e in sel], os.path.normpath(dst), FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR)

    def rename(self):
        idx = self.currentIndex()
        if idx.isValid() and self.path != PC:
            self.edit(self.model_.index(idx.row(), 0))

    def new_folder(self):
        if self.path == PC:
            return
        base, name, n = '새 폴더', '새 폴더', 2
        while os.path.exists(os.path.join(self.path, name)):
            name, n = f'{base} ({n})', n + 1
        try:
            os.mkdir(os.path.join(self.path, name))
        except OSError as e:
            return QtWidgets.QMessageBox.warning(self, APP, f'폴더를 만들 수 없습니다.\n{e}')
        self.reload(select=[name])
        self.rename()

    def copy_paths(self):
        sel = self.selected()
        QtWidgets.QApplication.clipboard().setText('\n'.join(e.path for e in sel) if sel else self.path)

    def properties(self):
        sel = self.selected()
        target = sel[0].path if sel else self.path
        if WIN and target != PC:
            ctypes.windll.shell32.SHObjectProperties(int(self.main.winId()), 2, target, None)
        elif MAC and target != PC:                                 # 파인더의 '정보 가져오기'
            script = 'tell application "Finder" to open information window of (POSIX file (item 1 of argv) as alias)\ntell application "Finder" to activate'
            subprocess.Popen(['osascript', '-e', 'on run argv', '-e', script, '-e', 'end run', target])

    def reveal(self):
        sel = self.selected()
        if MAC and self.path != PC:
            subprocess.Popen(['open', '-R', sel[0].path] if sel else ['open', self.path])
        if WIN:
            subprocess.Popen(['explorer', '/select,', sel[0].path] if sel and self.path != PC else ['explorer', sel[0].path if sel else ('shell:MyComputerFolder' if self.path == PC else self.path)])

    # ---- 우클릭 메뉴
    def context_menu(self, pos):
        idx = self.indexAt(pos)
        if not idx.isValid():
            self.clearSelection()
        sel, pane = self.selected(), self.main.pane_of(self)
        menu = QtWidgets.QMenu(self)
        if sel:
            menu.addAction('열기', lambda: [self.open_index(self.model_.index(self.model_.rows.index(e), 0)) for e in sel[:10]])
            if sel[0].is_dir:
                menu.addAction('새 탭에서 열기\tShift+Enter', lambda: pane.add_tab(sel[0].path))
                menu.addAction('오른쪽 새 창에서 열기', lambda: self.main.split(pane, Qt.Horizontal, sel[0].path))
                menu.addAction('아래 새 창에서 열기', lambda: self.main.split(pane, Qt.Vertical, sel[0].path))
                menu.addAction('즐겨찾기에 추가', lambda: self.main.add_favorite(sel[0].path))
        pc = self.path == PC
        if sel and not pc:
            menu.addSeparator()
            menu.addAction('잘라내기\tCtrl+X', lambda: self.copy(True))
            menu.addAction('복사\tCtrl+C', self.copy)
        if not pc:
            a = menu.addAction('붙여넣기\tCtrl+V', self.paste)
            cb = QtWidgets.QApplication.clipboard().mimeData()
            a.setEnabled(bool(cb and cb.hasUrls()))
        menu.addAction('경로 복사', self.copy_paths)
        menu.addSeparator()
        if sel and not pc:
            menu.addAction('이름 바꾸기\tF2', self.rename)
            menu.addAction('삭제(휴지통)\tDel', self.delete)
        if not pc:
            nm = menu.addMenu('새로 만들기')
            nm.addAction('폴더\tCtrl+Shift+N', self.new_folder)
            nm.addAction('텍스트 문서', self.new_file)
            menu.addAction('폴더 크기 계산', self.calc_sizes)
            if WIN or MAC:
                menu.addAction('터미널에서 열기', self.terminal)
        menu.addAction('새로 고침\tF5', self.reload)
        if MAC:
            menu.addSeparator()
            menu.addAction('Finder 창으로 열기\tCtrl+Enter', self.open_in_explorer)
            menu.addAction('Finder 에서 위치 보기', self.reveal)
            menu.addAction('정보 가져오기', self.properties)
        if WIN:
            menu.addSeparator()
            menu.addAction('윈도우 탐색기 창으로 열기\tCtrl+Enter', self.open_in_explorer)
            menu.addAction('윈도우 탐색기에서 위치 보기', self.reveal)
            if sel and not pc:
                gpos = self.viewport().mapToGlobal(pos)
                menu.addAction('윈도우 메뉴 더 보기…', lambda: self.native(sel, gpos))
            menu.addAction('속성', self.properties)
        menu.exec(self.viewport().mapToGlobal(pos))

    def native(self, sel, gpos):
        try:
            if not native_menu(int(self.main.winId()), [e.path for e in sel], gpos):
                QtWidgets.QMessageBox.information(self, APP, '윈도우 메뉴를 쓰려면 pywin32 설치가 필요합니다.\n(pip install pywin32)')
        except Exception as e:                                     # 셸 메뉴는 환경을 타므로 프로그램이 죽지 않게
            QtWidgets.QMessageBox.warning(self, APP, f'윈도우 메뉴를 띄우지 못했습니다.\n{type(e).__name__}: {e}')
        self.timer.start()

    # ---- 키보드
    def keyPressEvent(self, ev):
        k, mod = ev.key(), ev.modifiers() & ~Qt.KeypadModifier
        ctrl, shift, alt = mod == Qt.ControlModifier, mod == Qt.ShiftModifier, mod == Qt.AltModifier
        if self.state() == self.State.EditingState:
            return super().keyPressEvent(ev)
        if k == Qt.Key_Backspace or (alt and k == Qt.Key_Up):
            self.up()
        elif alt and k == Qt.Key_Left:
            self.back()
        elif alt and k == Qt.Key_Right:
            self.forward()
        elif k == Qt.Key_Escape and self.main.isFullScreen():
            self.main.toggle_full()
        elif ctrl and k == Qt.Key_N:                                # Q-Dir 식 단축키들
            self.new_folder()
        elif mod == (Qt.ControlModifier | Qt.ShiftModifier) and k == Qt.Key_T:
            pn = self.main.pane_of(self)
            [pn.add_tab(e.path) for e in self.selected()[:10] if e.is_dir]
        elif k == Qt.Key_F4 and not mod:
            pn = self.main.pane_of(self); pn.addr.setFocus(); pn.addr.showPopup()
        elif alt and k == Qt.Key_S:
            self.main.pane_of(self).focus_addr()
        elif alt and k in (Qt.Key_Return, Qt.Key_Enter):
            self.properties()
        elif ctrl and k == Qt.Key_M:
            pn = self.main.pane_of(self)
            pn.filt.clear() if pn.filt.text() else pn.focus_filter()
        elif ctrl and k == Qt.Key_Q:
            self.main.m_fav.popup(self.mapToGlobal(QtCore.QPoint(20, 20)))
        elif k == Qt.Key_F8 and not mod:
            pn = self.main.pane_of(self); pn.fill_go(); pn.b_go.menu().popup(self.mapToGlobal(QtCore.QPoint(20, 20)))
        elif alt and k == Qt.Key_K:
            self.send_to(move=False)
        elif alt and k == Qt.Key_M:
            self.send_to(move=True)
        elif k == Qt.Key_F5:
            self.reload()
        elif k == Qt.Key_F2:
            self.rename()
        elif k == Qt.Key_Delete:
            self.delete(permanent=shift)
        elif ctrl and k == Qt.Key_T:                                # 탭 단축키(창 단위 단축키가 못 받았을 때를 대비해 여기서도 처리)
            self.main.pane_of(self).add_tab(self.path)
        elif ctrl and k == Qt.Key_W:
            pn = self.main.pane_of(self); pn.close_tab(pn.tabs.currentIndex())
        elif ctrl and k == Qt.Key_K:
            self.main.pane_of(self).add_tab(self.path, self.sort_state())
        elif ctrl and k == Qt.Key_C:
            self.copy()
        elif ctrl and k == Qt.Key_X:
            self.copy(True)
        elif ctrl and k == Qt.Key_V:
            self.paste()
        elif mod == (Qt.ControlModifier | Qt.ShiftModifier) and k == Qt.Key_N:
            self.new_folder()
        elif mod == (Qt.ControlModifier | Qt.ShiftModifier) and k == Qt.Key_A:
            self.invert_selection()
        elif mod == (Qt.ControlModifier | Qt.ShiftModifier) and k == Qt.Key_C:
            self.copy_paths()
        elif k in (Qt.Key_Return, Qt.Key_Enter) and ctrl:           # Ctrl+Enter: 고른 폴더를 윈도우 기본 탐색기 창으로 열기
            self.open_in_explorer()
        elif k in (Qt.Key_Return, Qt.Key_Enter) and shift:          # Shift+Enter: 고른 폴더를 새 탭에서 열기
            pane = self.main.pane_of(self)
            for e in self.selected()[:10]:
                target = self.folder_of(e)
                if target:
                    pane.add_tab(target)
        elif k in (Qt.Key_Return, Qt.Key_Enter) and not mod:
            sel = self.selected()
            if len(sel) == 1:
                self.open_entry(sel[0])
            else:
                for e in sel[:10]:
                    if not e.is_dir:
                        open_path(e.path, self)
        else:
            super().keyPressEvent(ev)

    def event(self, ev):
        # Tab: 다음 탐색창으로(Shift+Tab 이전 창) / Ctrl+Tab: 이 창의 다음 탭(Ctrl+Shift+Tab 이전 탭)
        if ev.type() == QtCore.QEvent.KeyPress and ev.key() in (Qt.Key_Tab, Qt.Key_Backtab) and self.state() != self.State.EditingState:
            mod = ev.modifiers()
            step = -1 if (ev.key() == Qt.Key_Backtab or mod & Qt.ShiftModifier) else 1
            if mod & Qt.ControlModifier:
                self.main.pane_of(self).next_tab(step)
            elif not mod & Qt.AltModifier:
                self.main.next_pane(step)
            else:
                return super().event(ev)
            return True
        return super().event(ev)

    def mousePressEvent(self, ev):
        if ev.button() == Qt.BackButton:
            return self.back()
        if ev.button() == Qt.ForwardButton:
            return self.forward()
        super().mousePressEvent(ev)

    # ---- 끌어다 놓기
    def drop_target(self, ev):
        idx = self.indexAt(ev.position().toPoint())
        if idx.isValid() and self.model_.rows[idx.row()].is_dir:
            return self.model_.rows[idx.row()].path
        return self.path

    def drop_action(self, ev, srcs, dst):
        mod = ev.keyboardModifiers()
        if mod & Qt.ControlModifier:
            return Qt.CopyAction
        if mod & Qt.ShiftModifier:
            return Qt.MoveAction
        same_drive = os.path.splitdrive(os.path.abspath(srcs[0]))[0].casefold() == os.path.splitdrive(os.path.abspath(dst))[0].casefold()
        return Qt.MoveAction if same_drive else Qt.CopyAction

    def dragEnterEvent(self, ev):
        ev.acceptProposedAction() if ev.mimeData().hasUrls() else ev.ignore()

    def dragMoveEvent(self, ev):
        if not ev.mimeData().hasUrls():
            return ev.ignore()
        srcs = [u.toLocalFile() for u in ev.mimeData().urls() if u.isLocalFile()]
        if not srcs:
            return ev.ignore()
        dst = self.drop_target(ev)
        if dst == PC:
            return ev.ignore()
        act = self.drop_action(ev, srcs, dst)
        inside = any(os.path.normcase(dst) == os.path.normcase(s) or os.path.normcase(dst).startswith(os.path.normcase(s) + os.sep) for s in srcs)
        same = all(os.path.normcase(os.path.dirname(s)) == os.path.normcase(dst) for s in srcs)
        if inside or (same and act == Qt.MoveAction):
            return ev.ignore()
        ev.setDropAction(act); ev.accept()

    def dropEvent(self, ev):
        srcs = [u.toLocalFile() for u in ev.mimeData().urls() if u.isLocalFile()]
        if not srcs:
            return ev.ignore()
        dst = self.drop_target(ev)
        if dst == PC:
            return ev.ignore()
        act = self.drop_action(ev, srcs, dst)
        same = all(os.path.normcase(os.path.dirname(s)) == os.path.normcase(dst) for s in srcs)
        if same and act == Qt.MoveAction:
            return ev.ignore()
        ev.setDropAction(Qt.CopyAction); ev.accept()               # 원본 정리는 아래 작업이 직접 함(끌기 쪽이 지우지 않도록 복사로 알림)
        self.run_op(FO_MOVE if act == Qt.MoveAction else FO_COPY, srcs, dst,
                    FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | (FOF_RENAMEONCOLLISION if same else 0))


# ---------------------------------------------------------------- 탐색창(주소창 + 탭)
_ICONS = {}


def ico(kind):
    """단추 그림. 그림 파일 없이 직접 그려서 씀(Q-Dir 과 비슷한 모양: 파란 동그라미 화살표, 폴더+초록 화살표 …)"""
    if kind in _ICONS:
        return _ICONS[kind]
    C = QtGui.QColor
    P = lambda *xy: QtGui.QPolygonF([QtCore.QPointF(xy[i], xy[i + 1]) for i in range(0, len(xy), 2)])
    pm = QtGui.QPixmap(64, 64); pm.fill(Qt.transparent)
    p = QtGui.QPainter(pm); p.setRenderHint(QtGui.QPainter.Antialiasing)
    pen = lambda col, w=3: p.setPen(QtGui.QPen(C(col), w, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin))

    def folder():
        pen('#B07D12', 2.5); p.setBrush(C('#E9B53A')); p.drawRoundedRect(QtCore.QRectF(4, 12, 26, 14), 4, 4)
        p.setBrush(C('#F7D36B')); p.drawRoundedRect(QtCore.QRectF(4, 19, 54, 36), 5, 5)

    def page(x, y, w=28, h=36):
        pen('#5B6B7B', 2.5); p.setBrush(C('white')); p.drawRoundedRect(QtCore.QRectF(x, y, w, h), 3, 3)
        pen('#9AA7B4', 2)
        for k in (10, 18, 26):
            p.drawLine(QtCore.QPointF(x + 6, y + k), QtCore.QPointF(x + w - 6, y + k))

    def window():
        pen('#3C4A57', 3); p.setBrush(C('white')); p.drawRoundedRect(QtCore.QRectF(5, 9, 54, 46), 4, 4)

    if kind in ('back', 'fwd'):
        p.setPen(Qt.NoPen); p.setBrush(C('#2F7DE1')); p.drawEllipse(QtCore.QRectF(4, 4, 56, 56))
        p.setBrush(C('white'))
        a = P(14, 32, 34, 14, 34, 25, 50, 25, 50, 39, 34, 39, 34, 50)
        if kind == 'fwd':
            a = QtGui.QTransform().translate(64, 0).scale(-1, 1).map(a)
        p.drawPolygon(a)
    elif kind == 'up':
        folder()
        pen('#1B6E2E', 2.5); p.setBrush(C('#3DBE55')); p.drawPolygon(P(42, 4, 60, 24, 50, 24, 50, 44, 34, 44, 34, 24, 24, 24))
    elif kind == 'refresh':
        pen('#2F7DE1', 8); p.setBrush(Qt.NoBrush)
        p.drawArc(QtCore.QRectF(12, 12, 40, 40), 40 * 16, 190 * 16); p.drawArc(QtCore.QRectF(12, 12, 40, 40), 220 * 16, 190 * 16)
        p.setPen(Qt.NoPen); p.setBrush(C('#2F7DE1'))
        p.drawPolygon(P(40, 2, 60, 14, 40, 26)); p.drawPolygon(P(24, 62, 4, 50, 24, 38))
    elif kind == 'newfolder':
        folder()
        pen('#C8510A', 2); p.setBrush(C('#FF8A1F'))
        star = []
        import math
        for k in range(16):
            r, an = (15 if k % 2 == 0 else 6.5), math.pi * k / 8
            star += [46 + r * math.cos(an), 16 + r * math.sin(an)]
        p.drawPolygon(P(*star))
    elif kind == 'rename':
        pen('#5B6B7B', 2.5); p.setBrush(C('white')); p.drawRoundedRect(QtCore.QRectF(3, 18, 58, 28), 4, 4)
        f = QtGui.QFont(); f.setPixelSize(24); f.setBold(True); p.setFont(f); pen('#22303C')
        p.drawText(QtCore.QRectF(7, 18, 36, 28), Qt.AlignCenter, 'ab')
        pen('#2F7DE1', 4); p.drawLine(48, 12, 48, 52)
    elif kind == 'cut':
        pen('#3C4A57', 5); p.drawLine(18, 6, 42, 42); p.drawLine(46, 6, 22, 42)
        pen('#C62828', 5); p.setBrush(Qt.NoBrush); p.drawEllipse(QtCore.QRectF(6, 40, 18, 18)); p.drawEllipse(QtCore.QRectF(40, 40, 18, 18))
    elif kind == 'copy':
        page(8, 6); page(26, 22)
    elif kind == 'paste':
        pen('#6B4A1E', 2.5); p.setBrush(C('#C9995A')); p.drawRoundedRect(QtCore.QRectF(6, 10, 40, 50), 4, 4)
        p.setBrush(C('#8C9AA8')); p.drawRoundedRect(QtCore.QRectF(16, 4, 20, 12), 3, 3)
        page(28, 24, 30, 36)
    elif kind == 'delete':
        pen('#D32F2F', 11); p.drawLine(14, 14, 50, 50); p.drawLine(50, 14, 14, 50)
    elif kind == 'tabx':
        pen('#4A5560', 8); p.drawLine(14, 14, 50, 50); p.drawLine(50, 14, 14, 50)
    elif kind == 'close':
        pen('#5B6B7B', 7); p.drawLine(18, 18, 46, 46); p.drawLine(46, 18, 18, 46)
    elif kind == 'sort':
        pen('#2F7DE1', 6); p.drawLine(16, 8, 16, 54)
        p.setPen(Qt.NoPen); p.setBrush(C('#2F7DE1')); p.drawPolygon(P(4, 42, 28, 42, 16, 60))
        pen('#3C4A57', 6)
        for k, w_ in enumerate((14, 20, 26, 32)):
            p.drawLine(34, 10 + k * 14, 34 + w_ - 6, 10 + k * 14)
    elif kind == 'grip':
        p.setPen(Qt.NoPen); p.setBrush(C('#5B6B7B'))
        for gx in (22, 42):
            for gy in (12, 32, 52):
                p.drawEllipse(QtCore.QRectF(gx - 6, gy - 6, 12, 12))
    elif kind == 'pc':
        pen('#22303C', 3); p.setBrush(C('#3D9BEF')); p.drawRoundedRect(QtCore.QRectF(4, 8, 56, 36), 4, 4)
        p.setBrush(C('#5B6B7B')); p.drawRect(QtCore.QRectF(26, 44, 12, 8)); p.drawRoundedRect(QtCore.QRectF(14, 52, 36, 6), 2, 2)
    elif kind == 'addpane':
        window(); pen('#3C4A57', 3); p.drawLine(32, 9, 32, 55)
        p.setPen(Qt.NoPen); p.setBrush(C(GREEN)); p.drawEllipse(QtCore.QRectF(30, 30, 32, 32))
        pen('white', 6); p.drawLine(46, 37, 46, 55); p.drawLine(37, 46, 55, 46)
    elif kind.startswith('side_'):
        window()
        r = {'left': (5, 9, 27, 46), 'right': (32, 9, 27, 46), 'up': (5, 9, 54, 23), 'down': (5, 32, 54, 23)}[kind[5:]]
        pen(DARK, 3); p.setBrush(C(GREEN)); p.drawRoundedRect(QtCore.QRectF(*r), 4, 4)
        cx, cy = r[0] + r[2] / 2, r[1] + r[3] / 2
        pen('white', 5); p.drawLine(QtCore.QPointF(cx - 8, cy), QtCore.QPointF(cx + 8, cy)); p.drawLine(QtCore.QPointF(cx, cy - 8), QtCore.QPointF(cx, cy + 8))
    p.end()
    _ICONS[kind] = QtGui.QIcon(pm)
    return _ICONS[kind]


SIDES = {'up': ('위에', 0, 1), 'left': ('왼쪽에', 1, 0), 'right': ('오른쪽에', 1, 2), 'down': ('아래에', 2, 1)}


class SplitPicker(QtWidgets.QMenu):
    """창 추가 위치 고르기: 가운데가 '지금 창', 둘레의 네 단추가 붙일 방향. 단추에 마우스를 올리면 새 창이 생길 자리가 화면에 초록색으로 표시됨"""

    def __init__(self, main, get_pane, parent=None):
        super().__init__(parent)
        self.main, self.get_pane = main, get_pane
        box = QtWidgets.QWidget(); g = QtWidgets.QGridLayout(box); g.setContentsMargins(10, 8, 10, 10); g.setSpacing(6)
        head = QtWidgets.QLabel('새 창을 어디에 붙일까요?'); head.setObjectName('pickhead'); g.addWidget(head, 0, 0, 1, 3, Qt.AlignCenter)
        mid = QtWidgets.QLabel('지금 창'); mid.setObjectName('pickmid'); mid.setAlignment(Qt.AlignCenter); mid.setMinimumSize(84, 58)
        g.addWidget(mid, 2, 1)
        for side, (label, r, c) in SIDES.items():
            b = QtWidgets.QToolButton(text=label, icon=ico('side_' + side), toolButtonStyle=Qt.ToolButtonTextUnderIcon, autoRaise=True)
            b.setIconSize(QtCore.QSize(34, 34)); b.setMinimumSize(84, 62); b.setObjectName('pickbtn'); b.side = side
            b.clicked.connect(lambda _=False, s=side: self.choose(s)); b.installEventFilter(self)
            g.addWidget(b, r + 1, c)
        act = QtWidgets.QWidgetAction(self); act.setDefaultWidget(box); self.addAction(act)
        self.aboutToHide.connect(lambda: self.preview(None))

    def preview(self, side):
        for pn in self.main.panes():
            pn.preview(side if pn is self.get_pane() else None)

    def eventFilter(self, obj, ev):
        if ev.type() == QtCore.QEvent.Enter:
            self.preview(obj.side)
        elif ev.type() == QtCore.QEvent.Leave:
            self.preview(None)
        return False

    def choose(self, side):
        pane = self.get_pane()
        self.close()
        self.main.split(pane, Qt.Horizontal if side in ('left', 'right') else Qt.Vertical, before=side in ('left', 'up'))


class AddStrip(QtWidgets.QToolButton):
    """화면 가장자리의 '+' 띠: 마우스를 올리면 바로 안내 문구가 뜨고, 누르면 그쪽에 탐색창이 하나 붙음"""

    def __init__(self, tip, fn, vertical):
        super().__init__(text='+', autoRaise=True, focusPolicy=Qt.NoFocus)
        self.tip = tip
        self.setObjectName('addstrip'); self.setCursor(Qt.PointingHandCursor)
        if vertical:
            self.setFixedWidth(18); self.setSizePolicy(QtWidgets.QSizePolicy.Fixed, QtWidgets.QSizePolicy.Expanding)
        else:
            self.setFixedHeight(18); self.setSizePolicy(QtWidgets.QSizePolicy.Expanding, QtWidgets.QSizePolicy.Fixed)
        self.clicked.connect(fn)

    def enterEvent(self, ev):
        QtWidgets.QToolTip.showText(QtGui.QCursor.pos(), self.tip, self)
        super().enterEvent(ev)


class TabBar(QtWidgets.QTabBar):
    """탭이 많아져 한 줄에 다 안 들어가면, 긴 탭부터 폭을 줄여 전부 보이게 하는 탭 줄.
    줄어든 탭은 이름 뒤가 … 로 잘리고(전체 경로는 풍선말), 더 좁아지면 지금 탭만 닫기 단추를 남긴다.
    MINW 까지 줄여도 안 들어갈 때만 좌우 넘김 단추가 나온다."""
    MINW = 26          # 탭 하나의 가장 좁은 폭
    SLIM_AT = 72       # 탭 폭이 이보다 좁아지면 지금 탭이 아닌 탭의 닫기 단추를 숨김
    XW, XGAP = 15, 19  # 닫기 단추 크기, 단추가 탭에서 차지하는 폭(단추 + 왼쪽 여백)

    def __init__(self, *a):
        super().__init__(*a)
        self.setElideMode(Qt.ElideRight)
        self.currentChanged.connect(lambda _i: self.tidy())

    def room(self):
        tw = self.parent()
        if not isinstance(tw, QtWidgets.QTabWidget):
            return self.width()
        w = tw.width()
        c = tw.cornerWidget(Qt.TopRightCorner)
        if c is not None:
            w -= c.sizeHint().width()
        return max(w - 2, 0)

    def slim(self, i):
        x = self.tabButton(i, QtWidgets.QTabBar.RightSide)
        return x is not None and x.maximumWidth() == 0

    def full(self, i):
        """닫기 단추가 있을 때의 원래 폭"""
        return QtWidgets.QTabBar.tabSizeHint(self, i).width() + (self.XGAP if self.slim(i) else 0)

    @staticmethod
    def fill(nat, room, floor):
        """짧은 탭은 그대로 두고 긴 탭끼리 남은 폭을 나눴을 때의 최대 폭 (다 들어가면 None)"""
        nat = sorted(nat)
        if sum(nat) <= room:
            return None
        used, n = 0, len(nat)
        for k, w in enumerate(nat):
            share = (room - used) // (n - k)
            if w > share:
                return max(share, floor)
            used += w
        return None

    def plan(self):
        """(좁은 상태인지, 탭 최대 폭) — 원래 폭과 창 폭만으로 정하므로 단추를 숨겨도 결과가 흔들리지 않음"""
        nat = [self.full(i) for i in range(self.count())]
        cap = self.fill(nat, self.room(), self.MINW + self.XGAP)
        if cap is None or cap >= self.SLIM_AT:
            return False, cap
        cur = self.currentIndex()
        rest = [w if i == cur else w - self.XGAP for i, w in enumerate(nat)]
        return True, self.fill([w - self.XGAP for w in nat], self.room() - self.XGAP, self.MINW) or max(rest)

    def tabSizeHint(self, i):
        s = QtWidgets.QTabBar.tabSizeHint(self, i)
        tight, cap = self.plan()
        if cap is None:
            return s
        w = self.full(i)
        if tight:
            w = min(w, cap + self.XGAP) if i == self.currentIndex() else min(w - self.XGAP, cap)
        else:
            w = min(w, cap)
        s.setWidth(w)
        return s

    def minimumTabSizeHint(self, i):
        s = self.tabSizeHint(i)
        s.setWidth(min(s.width(), self.MINW))
        return s

    def tidy(self):
        """좁은 상태면 지금 탭만 닫기 단추를 보이고, 아니면 모두 보임"""
        tight = self.plan()[0]
        changed = False
        for i in range(self.count()):
            x = self.tabButton(i, QtWidgets.QTabBar.RightSide)
            if x is None:
                continue
            hide = tight and i != self.currentIndex()
            if hide != (x.maximumWidth() == 0):
                x.setFixedSize(0 if hide else self.XW, self.XW)
                changed = True
            if x.isHidden() != hide:           # 탭 줄이 단추를 다시 보이게 하는 경우가 있어 따로 맞춤
                x.setVisible(not hide)
        if changed:
            self.setElideMode(self.elideMode())

    def tabLayoutChange(self):
        super().tabLayoutChange()
        self.tidy()

    def refit(self):
        self.setElideMode(self.elideMode())        # 탭 폭을 다시 계산하게 함
        self.tidy()


class Tabs(QtWidgets.QTabWidget):
    def __init__(self, **kw):
        super().__init__(**kw)
        self.setTabBar(TabBar())

    def resizeEvent(self, e):
        self.tabBar().refit()
        super().resizeEvent(e)


class Pane(QtWidgets.QFrame):
    def __init__(self, main, tabs=None, current=0):
        super().__init__()
        self.main = main
        self.setObjectName('pane'); self.setFrameShape(QtWidgets.QFrame.NoFrame)
        lay = QtWidgets.QVBoxLayout(self); lay.setContentsMargins(2, 2, 2, 2); lay.setSpacing(0)
        self.head = QtWidgets.QFrame(); self.head.setObjectName('head'); lay.addWidget(self.head)   # 창 머리띠(색으로 창의 시작을 구분)
        bar = QtWidgets.QHBoxLayout(self.head); bar.setContentsMargins(2, 2, 2, 2); bar.setSpacing(0)

        def btn(where, kind, tip, fn):
            b = QtWidgets.QToolButton(icon=ico(kind), toolTip=tip, autoRaise=True, focusPolicy=Qt.NoFocus)
            b.setIconSize(QtCore.QSize(18, 18))
            b.clicked.connect(lambda _=False: fn()); where.addWidget(b); return b
        # 위쪽 줄: 이동 단추 · 주소(지나온 폴더 목록) · 바로 가기 · 창 붙이기/닫기
        self.grip = QtWidgets.QLabel(); self.grip.setPixmap(ico('grip').pixmap(14, 18)); self.grip.setObjectName('grip')
        self.grip.setToolTip('끌어서 이 창을 다른 자리로 옮기기\n· 다른 창의 가장자리에 놓으면 그 창 옆으로\n· 다른 창의 가운데에 놓으면 서로 자리 바꿈\n· 화면 맨 바깥 가장자리에 놓으면 그쪽 끝에 길게(전체 높이·전체 폭) 붙음')
        self.grip.setCursor(Qt.OpenHandCursor); self.grip.installEventFilter(self); self.head.installEventFilter(self)
        bar.addWidget(self.grip)
        self.setAcceptDrops(True)
        self.b_back = btn(bar, 'back', '뒤로 (Alt+←)', lambda: self.view.back())
        self.b_fwd = btn(bar, 'fwd', '앞으로 (Alt+→)', lambda: self.view.forward())
        self.b_up = btn(bar, 'up', '상위 폴더 (Backspace)', lambda: self.view.up())
        self.b_ref = btn(bar, 'refresh', '새로 고침 (F5)', lambda: self.view.reload())
        self.addr = QtWidgets.QComboBox(editable=True, insertPolicy=QtWidgets.QComboBox.NoInsert, maxVisibleItems=20,
                                        toolTip='주소 — 직접 입력하거나, 오른쪽 화살표로 지나온 폴더를 고름 (Ctrl+L)')
        self.addr.setSizePolicy(QtWidgets.QSizePolicy.Ignored, QtWidgets.QSizePolicy.Fixed); self.addr.setMinimumWidth(70)
        self.addr.lineEdit().returnPressed.connect(self.addr_go)
        self.addr.lineEdit().installEventFilter(self); self.addr.installEventFilter(self)   # 포커스는 콤보가, 클릭은 입력칸이 받음
        self.addr.activated.connect(lambda i: self.view.go(self.addr.itemText(i)))
        bar.addWidget(self.addr, 1)
        self.b_sort = QtWidgets.QToolButton(icon=ico('sort'), toolTip='정렬 방법 고르기 (이 탭에만 적용, 폴더를 옮겨도 유지)', autoRaise=True,
                                            focusPolicy=Qt.NoFocus, popupMode=QtWidgets.QToolButton.InstantPopup)
        self.b_sort.setIconSize(QtCore.QSize(18, 18))
        self.b_sort.setMenu(QtWidgets.QMenu(self)); self.b_sort.menu().aboutToShow.connect(self.fill_sort); bar.addWidget(self.b_sort)
        self.b_go = QtWidgets.QToolButton(icon=ico('pc'), toolTip='내 PC · 드라이브 · 자주 쓰는 폴더 · 즐겨찾기로 바로 가기', autoRaise=True,
                                          focusPolicy=Qt.NoFocus, popupMode=QtWidgets.QToolButton.InstantPopup)
        self.b_go.setMenu(QtWidgets.QMenu(self)); self.b_go.menu().aboutToShow.connect(self.fill_go); bar.addWidget(self.b_go)
        self.b_add = QtWidgets.QToolButton(icon=ico('addpane'), toolTip='창 추가하기 — 누르면 이 창의 위·아래·왼쪽·오른쪽 중 붙일 자리를 고름',
                                           autoRaise=True, focusPolicy=Qt.NoFocus, popupMode=QtWidgets.QToolButton.InstantPopup)
        self.b_add.setIconSize(QtCore.QSize(18, 18)); self.b_add.setMenu(SplitPicker(main, lambda: self, self)); bar.addWidget(self.b_add)
        self.ghost = QtWidgets.QLabel('새 창', self); self.ghost.setObjectName('ghost'); self.ghost.setAlignment(Qt.AlignCenter)
        self.ghost.setAttribute(Qt.WA_TransparentForMouseEvents); self.ghost.hide()
        self.b_close = btn(bar, 'close', '이 탐색창 닫기', lambda: main.close_pane(self))
        self.tabs = Tabs(documentMode=True, tabsClosable=False, movable=True)   # 닫기 단추는 탭마다 작은 것을 직접 붙임
        self.tabs.tabBar().setExpanding(False)
        self.tabs.tabBar().installEventFilter(self)                 # 가운데 단추(휠) 클릭으로 탭 닫기
        self.tabs.currentChanged.connect(lambda _i: self.sync())
        plus = QtWidgets.QToolButton(text='+', toolTip='새 탭 (Ctrl+T)', autoRaise=True, focusPolicy=Qt.NoFocus)
        plus.clicked.connect(lambda: self.add_tab(self.view.path))
        self.tabs.setCornerWidget(plus, Qt.TopRightCorner)
        lay.addWidget(self.tabs, 1)
        # 아래쪽 줄: 선택 정보 · 필터 · 자주 쓰는 작업 단추
        self.foot = QtWidgets.QFrame(); self.foot.setObjectName('foot'); lay.addWidget(self.foot)
        foot = QtWidgets.QHBoxLayout(self.foot); foot.setContentsMargins(2, 1, 2, 1); foot.setSpacing(0)
        self.status = QtWidgets.QLabel(); self.status.setObjectName('status'); foot.addWidget(self.status, 1)
        self.status.setSizePolicy(QtWidgets.QSizePolicy.Ignored, QtWidgets.QSizePolicy.Preferred)
        self.filt = QtWidgets.QLineEdit(placeholderText='필터', clearButtonEnabled=True, maximumWidth=110,
                                        toolTip='이름에 들어간 글자로 걸러 보기 (*.xlsx 처럼 써도 됨, Ctrl+F)')
        self.filt.textChanged.connect(lambda t: self.view.set_filter(t)); foot.addWidget(self.filt)
        self.f_newfolder = btn(foot, 'newfolder', '새 폴더 만들기 — 이 창에 보이는 폴더 안에 (Ctrl+Shift+N)', lambda: self.view.new_folder())
        self.f_rename = btn(foot, 'rename', '이름 바꾸기 (F2)', lambda: self.view.rename())
        self.f_cut = btn(foot, 'cut', '잘라내기 (Ctrl+X)', lambda: self.view.copy(True))
        self.f_copy = btn(foot, 'copy', '복사 (Ctrl+C)', lambda: self.view.copy())
        self.f_paste = btn(foot, 'paste', '붙여넣기 (Ctrl+V)', lambda: self.view.paste())
        self.f_delete = btn(foot, 'delete', '삭제 — 휴지통으로 (Del)', lambda: self.view.delete())
        # 창이 좁아지면 덜 쓰는 단추부터 숨김(앞에 있을수록 먼저). 우클릭 메뉴·단축키로는 계속 쓸 수 있음
        self.head_order = [self.b_ref, self.b_fwd, self.b_go, self.b_sort, self.b_back, self.b_add, self.b_up, self.grip]
        self.foot_order = [self.filt, self.f_rename, self.f_newfolder, self.f_cut, self.f_copy, self.f_paste, self.f_delete]
        self.setMinimumWidth(110)
        self.tabs.blockSignals(True)                               # 탭을 채우는 동안에는 갱신하지 않음. 폴더는 탭이 처음 보일 때 읽음
        for t in (tabs or [{'path': main.home}]):
            self.add_tab(t['path'], t.get('sort'), load=False)
        self.tabs.setCurrentIndex(max(0, min(current, self.tabs.count() - 1)))
        self.tabs.blockSignals(False)
        self.sync()
        for seq, fn in (('Ctrl+T', lambda: self.add_tab(self.view.path)), ('Ctrl+W', lambda: self.close_tab(self.tabs.currentIndex())),
                        ('Ctrl+L', self.focus_addr), ('Alt+D', self.focus_addr), ('Ctrl+F', self.focus_filter), ('Ctrl+K', lambda: self.add_tab(self.view.path, self.view.sort_state()))):
            sc = QtGui.QShortcut(QtGui.QKeySequence(seq), self)      # 이 창 안에 포커스가 있을 때만 동작(창마다 같은 키를 쓰므로 범위를 꼭 창으로 한정)
            sc.setContext(Qt.WidgetWithChildrenShortcut)
            sc.activated.connect(fn)

    def resizeEvent(self, ev):
        super().resizeEvent(ev)
        self.fit()

    def fit(self):
        w = self.width() - 8
        for order, fixed in ((self.head_order, self.b_close.sizeHint().width() + 74), (self.foot_order, 34)):
            need = fixed + sum(b.sizeHint().width() for b in order)
            for b in order:
                hide = need > w and not (b is self.filt and (b.text() or b.hasFocus()))   # 필터가 걸려 있으면 숨기지 않음(걸린 줄 모르게 되므로)
                b.setVisible(not hide)
                if hide:
                    need -= b.sizeHint().width()

    # ---- 창 끌어 옮기기
    def start_drag(self):
        if len(self.main.panes()) < 2:
            return
        drag = QtGui.QDrag(self)
        md = QtCore.QMimeData(); md.setData(PANE_MIME, b'1'); drag.setMimeData(md)
        shot = self.grab().scaledToWidth(220, Qt.SmoothTransformation)
        drag.setPixmap(shot); drag.setHotSpot(QtCore.QPoint(20, 12))
        self.main.drag_pane = self
        try:
            drag.exec(Qt.MoveAction)
        finally:
            self.main.drag_pane = None
            for pn in self.main.panes():
                pn.preview(None)
            self.main.show_edge(None)

    def drop_side(self, pos):
        """놓는 자리: 가장자리 30% 안이면 그쪽(left/right/up/down), 가운데면 자리 바꾸기(swap)"""
        w, h = max(self.width(), 1), max(self.height(), 1)
        fx, fy = pos.x() / w, pos.y() / h
        near = min((fx, 'left'), (1 - fx, 'right'), (fy, 'up'), (1 - fy, 'down'))
        return near[1] if near[0] < 0.3 else 'swap'

    def edge_side(self, pos):
        """끌고 있는 위치가 화면 전체(모든 탐색창을 합친 영역)의 바깥 가장자리 띠 안이면 그쪽(left/right/up/down), 아니면 ''"""
        root = self.main.root
        g = self.mapTo(root, pos)
        m, w, h = EDGE_ZONE, root.width(), root.height()
        near = min((g.x(), 'left'), (w - g.x(), 'right'), (g.y(), 'up'), (h - g.y(), 'down'))
        return near[1] if near[0] < m else ''

    def drag_target(self, ev):
        """→ ('edge', 쪽): 화면 전체의 그쪽 끝에 길게 붙이기 / ('pane', 쪽): 이 창 옆에 붙이기·자리 바꾸기 / None: 놓을 수 없음"""
        src = getattr(self.main, 'drag_pane', None)
        if not ev.mimeData().hasFormat(PANE_MIME) or src is None:
            return None
        pos = ev.position().toPoint()
        edge = self.edge_side(pos)
        if edge:
            return ('edge', edge)
        return None if src is self else ('pane', self.drop_side(pos))

    def dragEnterEvent(self, ev):
        if ev.mimeData().hasFormat(PANE_MIME) and getattr(self.main, 'drag_pane', None) is not None:
            ev.setDropAction(Qt.MoveAction); ev.accept()
        else:
            ev.ignore()

    def dragMoveEvent(self, ev):
        t = self.drag_target(ev)
        for pn in self.main.panes():
            pn.preview(t[1] if (t and t[0] == 'pane' and pn is self) else None)
        self.main.show_edge(t[1] if t and t[0] == 'edge' else None)
        if not t:
            return ev.ignore()
        ev.setDropAction(Qt.MoveAction); ev.accept()

    def dragLeaveEvent(self, ev):
        self.preview(None); self.main.show_edge(None)

    def dropEvent(self, ev):
        src, t = getattr(self.main, 'drag_pane', None), self.drag_target(ev)
        self.preview(None); self.main.show_edge(None)
        if not t:
            return ev.ignore()
        ev.setDropAction(Qt.MoveAction); ev.accept()
        if t[0] == 'edge':                                         # 끌기가 끝난 뒤에 배치를 바꿈
            QtCore.QTimer.singleShot(0, lambda: self.main.move_edge(src, t[1]))
        else:
            QtCore.QTimer.singleShot(0, lambda: self.main.move_pane(src, self, t[1]))

    def eventFilter(self, obj, ev):
        if obj is self.tabs.tabBar() if hasattr(self, 'tabs') else False:
            if ev.type() == QtCore.QEvent.MouseButtonRelease and ev.button() == Qt.MiddleButton:
                self.close_tab(obj.tabAt(ev.position().toPoint()))
                return True
            return False
        if obj is self.grip or obj is self.head:                   # 손잡이(또는 머리띠 빈 곳)를 누른 채 끌면 창 옮기기 시작
            t = ev.type()
            if t == QtCore.QEvent.MouseButtonPress and ev.button() == Qt.LeftButton:
                self.press = ev.position().toPoint()
            elif t == QtCore.QEvent.MouseMove and getattr(self, 'press', None) is not None and ev.buttons() & Qt.LeftButton:
                if (ev.position().toPoint() - self.press).manhattanLength() >= QtWidgets.QApplication.startDragDistance():
                    self.press = None
                    self.start_drag()
                    return True
            elif t == QtCore.QEvent.MouseButtonRelease:
                self.press = None
        # 주소창을 클릭해 들어가면 주소 전체가 선택됨(바로 덮어쓰거나 복사할 수 있게). 이미 들어가 있을 때의 클릭은 평소처럼 커서 이동
        if hasattr(self, 'addr') and (obj is self.addr or obj is self.addr.lineEdit()):
            t, obj = ev.type(), self.addr.lineEdit()
            if t == QtCore.QEvent.FocusIn and ev.reason() not in (Qt.PopupFocusReason, Qt.ActiveWindowFocusReason):
                self.addr_fresh = True
                QtCore.QTimer.singleShot(0, obj.selectAll)
            elif t == QtCore.QEvent.MouseButtonRelease and getattr(self, 'addr_fresh', False):
                self.addr_fresh = False
                if not obj.hasSelectedText():                      # 클릭이 선택을 풀었으면 다시 전체 선택(끌어서 일부만 고른 경우는 그대로 둠)
                    QtCore.QTimer.singleShot(0, obj.selectAll)
            elif t == QtCore.QEvent.FocusOut:
                self.addr_fresh = False
        return super().eventFilter(obj, ev)

    def preview(self, side):
        """새 창이 생길 자리(이 창의 절반)를 초록색으로 미리 보여 줌. side=None 이면 지움"""
        if not side:
            return self.ghost.hide()
        w, h = self.width(), self.height()
        moving = getattr(self.main, 'drag_pane', None) is not None
        self.ghost.setText('자리 바꾸기' if side == 'swap' else ('여기로 이동' if moving else '새 창'))
        if side == 'swap':
            self.ghost.setGeometry(0, 0, w, h); self.ghost.raise_(); return self.ghost.show()
        self.ghost.setGeometry({'left': QtCore.QRect(0, 0, w // 2, h), 'right': QtCore.QRect(w - w // 2, 0, w // 2, h),
                                'up': QtCore.QRect(0, 0, w, h // 2), 'down': QtCore.QRect(0, h - h // 2, w, h // 2)}[side])
        self.ghost.raise_(); self.ghost.show()

    def fill_sort(self, m=None):
        m, v = m or self.b_sort.menu(), self.view
        m.clear()
        g1, g2 = QtGui.QActionGroup(m), QtGui.QActionGroup(m)
        for i, name in ((c, COLS[c]) for c in COL_ORDER):
            a = m.addAction(name, lambda i=i: v.set_sort(col=i)); a.setCheckable(True); a.setChecked(v.model_.col == i); g1.addAction(a)
        m.addSeparator()
        words = {0: ('오름차순 (가 → 하, 1 → 9)', '내림차순 (하 → 가, 9 → 1)'), 1: ('작은 것부터', '큰 것부터'),
                 2: ('오름차순', '내림차순'), 3: ('오래된 것부터', '최근 것부터')}[v.model_.col]
        for desc, name in enumerate(words):
            a = m.addAction(name, lambda d=bool(desc): v.set_sort(desc=d)); a.setCheckable(True); a.setChecked(v.model_.desc == bool(desc)); g2.addAction(a)
        m.addSeparator()
        if v.model_.col == 3:
            g3 = QtGui.QActionGroup(m)
            for mix, name in ((False, '폴더를 맨 위에 (파일만 날짜순)'), (True, '폴더·파일 구분 없이 전체 날짜순')):
                a = m.addAction(name, lambda x=mix: v.set_sort(mix=x)); a.setCheckable(True); a.setChecked(v.model_.mix == mix); g3.addAction(a)
            m.addSeparator()
        m.addAction('이 창의 모든 탭에 같은 정렬 적용', lambda: [self.tabs.widget(i).set_sort(v.model_.col, v.model_.desc, v.model_.mix) for i in range(self.tabs.count())])
        m.addAction('모든 창에 같은 정렬 적용', lambda: [x.set_sort(v.model_.col, v.model_.desc, v.model_.mix) for x in self.main.findChildren(FileView)])

    def fill_go(self):
        m = self.b_go.menu(); m.clear()
        m.addAction(PC, lambda: self.view.go(PC))
        for e in scan_pc():
            m.addAction(f'   {e.name}   —   {e.info}', lambda p=e.path: self.view.go(p))
        m.addSeparator()
        for name, loc in (('바탕화면', QtCore.QStandardPaths.DesktopLocation), ('문서', QtCore.QStandardPaths.DocumentsLocation),
                          ('다운로드', QtCore.QStandardPaths.DownloadLocation)):
            m.addAction(name, lambda p=QtCore.QStandardPaths.writableLocation(loc): self.view.go(p))
        if self.main.cfg['favorites']:
            m.addSeparator()
            for p in self.main.cfg['favorites']:
                m.addAction('★ ' + (os.path.basename(p) or p), lambda p=p: self.view.go(p)).setToolTip(p)
        m.setToolTipsVisible(True)

    @property
    def view(self):
        return self.tabs.currentWidget()

    def add_tab(self, path, sort=None, load=True):
        v = FileView(self.main, path, load)
        if sort:
            v.model_.col, v.model_.desc, v.model_.mix = int(sort[0]), bool(sort[1]), bool(sort[2]) if len(sort) > 2 else False
            v.model_.apply(); v.show_sort()
        v.navigated.connect(self.sync); v.picked.connect(self.sync_sel)
        i = self.tabs.addTab(v, '')
        x = QtWidgets.QToolButton(icon=ico('tabx'), toolTip='탭 닫기 (Ctrl+W)', autoRaise=True, focusPolicy=Qt.NoFocus)
        x.setObjectName('tabx'); x.setIconSize(QtCore.QSize(8, 8)); x.setFixedSize(15, 15)
        x.clicked.connect(lambda _=False, v=v: self.close_tab(self.tabs.indexOf(v)))
        self.tabs.tabBar().setTabButton(i, QtWidgets.QTabBar.RightSide, x)
        if load:
            self.tabs.setCurrentIndex(i)
            self.sync()
            v.setFocus()
        return v

    def close_tab(self, i):
        """탭 닫기. 마지막 탭이면(크롬처럼) 이 탐색창을 닫음 — 탐색창이 하나뿐이면 그대로 둠"""
        if i < 0:
            return
        if self.tabs.count() > 1:
            w = self.tabs.widget(i)
            self.tabs.removeTab(i); w.deleteLater()
            self.view.setFocus()
        else:
            self.main.close_pane(self)

    def next_tab(self, step=1):
        n = self.tabs.count()
        if n > 1:
            self.tabs.setCurrentIndex((self.tabs.currentIndex() + step) % n)
        self.view.setFocus()

    def focus_filter(self):
        self.filt.setVisible(True)                                 # 창이 좁아 숨겨져 있어도 단축키로 부르면 보이게
        self.filt.setFocus(); self.filt.selectAll()

    def focus_addr(self):
        self.addr.setFocus(); self.addr.lineEdit().selectAll()

    def addr_go(self):
        self.view.go(self.addr.currentText()); self.view.setFocus()

    def sync(self):
        """폴더·탭이 바뀌었을 때: 탭 이름, 주소, 단추 상태까지 전부 맞춤"""
        v = self.view
        if v is None:
            return
        for i in range(self.tabs.count()):
            p = self.tabs.widget(i).path
            name = os.path.basename(p) or p
            if self.tabs.tabText(i) != name:
                self.tabs.setTabText(i, name)
                self.tabs.setTabToolTip(i, p)
        if not self.addr.hasFocus():
            hist = list(dict.fromkeys(reversed(v.history)))          # 지나온 폴더(최근 것부터, 중복 없이)
            if hist != getattr(self, 'addr_items', None):
                self.addr_items = hist
                self.addr.blockSignals(True)
                self.addr.clear(); self.addr.addItems(hist)
                self.addr.blockSignals(False)
            if self.addr.currentText() != v.path:
                self.addr.blockSignals(True); self.addr.setEditText(v.path); self.addr.blockSignals(False)
        if self.filt.text() != v.model_.filter:
            self.filt.blockSignals(True); self.filt.setText(v.model_.filter); self.filt.blockSignals(False)
        self.b_back.setEnabled(v.hpos > 0); self.b_fwd.setEnabled(v.hpos < len(v.history) - 1)
        self.sync_sel(full=True, force=True)
        if self.main.active is self:
            self.main.setWindowTitle(f'{v.path} — {APP}')
            self.main.sync_tree(v.path)

    def sync_sel(self, full=False, force=False):
        """선택이 바뀌었을 때: 아래 상태 글자만 고침"""
        v = self.view
        if v is None or (not force and self.sender() not in (None, v)):   # 보이지 않는 탭에서 온 신호는 무시
            return
        m, sel = v.model_, v.selected()
        if m.error:
            txt = f'열 수 없음 — {m.error}'
        else:
            txt = f'{len(m.rows):,}개 항목' + (f' (전체 {len(m.all):,}개 중)' if m.filter else '')
            if sel:
                size = sum(e.size for e in sel if not e.is_dir)
                txt += f'  ·  {len(sel):,}개 선택' + (f' ({fmt_size(size)})' if any(not e.is_dir for e in sel) else '')
        if txt != self.status.text():
            self.status.setText(txt); self.status.setToolTip(txt)
        if self.main.active is self:
            self.main.sync_status(sel, disk=full)

    def state(self):
        return {'type': 'pane', 'current': self.tabs.currentIndex(),
                'tabs': [{'path': self.tabs.widget(i).path, 'sort': self.tabs.widget(i).sort_state()}
                         for i in range(self.tabs.count())]}


# ---------------------------------------------------------------- 주 창
class FindDialog(QtWidgets.QDialog):
    """찾기: 고른 폴더(와 하위 폴더)에서 이름으로 파일·폴더를 찾음. 결과를 두 번 누르면 그 창에서 해당 위치로 이동"""
    found = QtCore.Signal(list)
    done = QtCore.Signal(int, bool)
    LIMIT = 5000

    def __init__(self, main, folder):
        super().__init__(main)
        self.main, self.stop = main, threading.Event()
        self.setWindowTitle(f'찾기 — {APP}'); self.resize(900, 520)
        lay = QtWidgets.QVBoxLayout(self)
        top = QtWidgets.QHBoxLayout(); lay.addLayout(top)
        self.where = QtWidgets.QLineEdit(folder)
        self.what = QtWidgets.QLineEdit(placeholderText='찾을 이름 (일부만 써도 됨. *.xlsx, 보고서*2026* 처럼 써도 됨)')
        self.sub = QtWidgets.QCheckBox('하위 폴더 포함'); self.sub.setChecked(True)
        self.go_btn = QtWidgets.QPushButton('찾기'); self.go_btn.setDefault(True)
        top.addWidget(QtWidgets.QLabel('위치')); top.addWidget(self.where, 2)
        top.addWidget(QtWidgets.QLabel('이름')); top.addWidget(self.what, 2); top.addWidget(self.sub); top.addWidget(self.go_btn)
        self.list = QtWidgets.QTreeWidget(); self.list.setRootIsDecorated(False); self.list.setUniformRowHeights(True)
        self.list.setHeaderLabels(['이름', '폴더', '크기', '수정한 날짜']); self.list.setSortingEnabled(False)
        for i, wd in enumerate((260, 380, 80)):
            self.list.setColumnWidth(i, wd)
        lay.addWidget(self.list, 1)
        self.info = QtWidgets.QLabel('이름을 넣고 Enter'); lay.addWidget(self.info)
        self.go_btn.clicked.connect(self.start); self.what.returnPressed.connect(self.start)
        self.list.itemActivated.connect(self.jump)
        self.found.connect(self.add); self.done.connect(self.finish)
        self.what.setFocus()

    def start(self):
        if self.go_btn.text() == '중지':
            return self.stop.set()
        root, text = self.where.text().strip().strip('"'), self.what.text().strip()
        if not text or not os.path.isdir(root):
            return self.info.setText('찾을 이름을 넣어 주세요.' if not text else f'위치를 찾을 수 없습니다: {root}')
        self.list.clear(); self.stop.clear(); self.count = 0
        self.go_btn.setText('중지'); self.info.setText('찾는 중…')
        threading.Thread(target=self.work, args=(root, text, self.sub.isChecked()), daemon=True).start()

    def work(self, root, text, deep):
        n, batch, t0, stack = 0, [], time.time(), [root]
        while stack and not self.stop.is_set() and n < self.LIMIT:
            folder = stack.pop()
            try:
                entries = scan(folder, self.main.cfg['show_hidden'])
            except OSError:
                continue
            for e in entries:
                if e.is_dir and deep:
                    stack.append(e.path)
                if match_filter(e.name, text):
                    batch.append(e); n += 1
            if batch and time.time() - t0 > 0.3:
                if not self.send(self.found, batch):
                    return
                batch, t0 = [], time.time()
        if batch:
            self.send(self.found, batch)
        self.send(self.done, n, self.stop.is_set())

    def send(self, signal, *args):
        try:
            signal.emit(*args); return True
        except RuntimeError:                                       # 찾는 중에 창이 닫힘
            return False

    def add(self, batch):
        for e in batch:
            it = QtWidgets.QTreeWidgetItem([e.name, os.path.dirname(e.path), '' if e.is_dir else fmt_size(e.size),
                                            time.strftime('%Y-%m-%d %H:%M', time.localtime(e.mtime)) if e.mtime else ''])
            it.setData(0, Qt.UserRole, e.path); it.setTextAlignment(2, int(Qt.AlignRight | Qt.AlignVCenter))
            self.list.addTopLevelItem(it)
        self.count += len(batch); self.info.setText(f'찾는 중… {self.count:,}개')

    def finish(self, n, stopped):
        self.go_btn.setText('찾기')
        self.info.setText(f'{n:,}개 찾음' + (' (중지함)' if stopped else f' — {self.LIMIT:,}개에서 멈춤. 이름을 더 구체적으로 넣어 주세요.' if n >= self.LIMIT else '')
                          + ('   ·   두 번 누르면 지금 쓰는 창에서 그 위치로 이동' if n else ''))

    def jump(self, item, _col=0):
        path = item.data(0, Qt.UserRole)
        if self.main.active is not None:
            self.main.active.view.go(os.path.dirname(path), select=[os.path.basename(path)])
            self.main.activateWindow()

    def closeEvent(self, ev):
        self.stop.set(); super().closeEvent(ev)


PRESETS = {
    '1창': {'type': 'pane'},
    '2창 (좌우)': {'type': 'split', 'orient': 'h', 'children': [{'type': 'pane'}, {'type': 'pane'}]},
    '2창 (상하)': {'type': 'split', 'orient': 'v', 'children': [{'type': 'pane'}, {'type': 'pane'}]},
    '3창 (좌 1 + 우 2)': {'type': 'split', 'orient': 'h', 'children': [{'type': 'pane'}, {'type': 'split', 'orient': 'v', 'children': [{'type': 'pane'}, {'type': 'pane'}]}]},
    '3창 (가로로 나란히)': {'type': 'split', 'orient': 'h', 'children': [{'type': 'pane'}, {'type': 'pane'}, {'type': 'pane'}]},
    '4창 (2×2)': {'type': 'split', 'orient': 'v', 'children': [{'type': 'split', 'orient': 'h', 'children': [{'type': 'pane'}, {'type': 'pane'}]},
                                                              {'type': 'split', 'orient': 'h', 'children': [{'type': 'pane'}, {'type': 'pane'}]}]},
}


DEFAULT_LAYOUT = '4창 (2×2)'


def layout_icon(node, size=20):
    """배치 모양을 그린 작은 그림(도구줄 단추용)"""
    pm = QtGui.QPixmap(size * 2, size * 2); pm.fill(Qt.transparent)
    p = QtGui.QPainter(pm); p.setPen(QtGui.QPen(QtGui.QColor(DARK), 2)); p.setBrush(QtGui.QColor(PALE))

    def draw(n, r):
        kids = n.get('children') if n.get('type') == 'split' else None
        if not kids:
            return p.drawRect(r.adjusted(1, 1, -1, -1))
        for i in range(len(kids)):
            if n.get('orient') == 'h':
                draw(kids[i], QtCore.QRect(r.x() + r.width() * i // len(kids), r.y(), r.width() // len(kids), r.height()))
            else:
                draw(kids[i], QtCore.QRect(r.x(), r.y() + r.height() * i // len(kids), r.width(), r.height() // len(kids)))
    draw(node, QtCore.QRect(2, 4, size * 2 - 4, size * 2 - 8)); p.end()
    return QtGui.QIcon(pm)


class Main(QtWidgets.QMainWindow):
    op_done = QtCore.Signal(str, object)

    def __init__(self, cfg=None):
        super().__init__()
        self.cfg = cfg if cfg is not None else load_settings()
        self.home = os.path.expanduser('~')
        self.active = None
        self.drag_pane = None
        self.cut_paths = set()
        self.disk_cache = {}                                       # 드라이브 여유 공간(잠깐 기억해 매번 묻지 않음)
        self.undo = []                                             # 창 옮기기·창 닫기 직전의 배치(되돌리기용, 최근 20개)
        self.setWindowTitle(APP)
        self.resize(1500, 900)
        outer = QtWidgets.QWidget(); self.setCentralWidget(outer)
        grid = QtWidgets.QGridLayout(outer); grid.setContentsMargins(0, 0, 0, 0); grid.setSpacing(0)
        self.root = QtWidgets.QWidget()
        self.rl = QtWidgets.QVBoxLayout(self.root); self.rl.setContentsMargins(0, 0, 0, 0)
        grid.addWidget(self.root, 0, 0)
        grid.addWidget(AddStrip('창 추가하기 — 화면 전체의 오른쪽 끝에 세로로 긴 창', lambda: self.add_edge(Qt.Horizontal), True), 0, 1)
        grid.addWidget(AddStrip('창 추가하기 — 화면 전체의 아래쪽 끝에 가로로 긴 창', lambda: self.add_edge(Qt.Vertical), False), 1, 0)
        self.top = None
        self.make_tree()
        start = self.cfg.get('start', 'last')
        self.set_layout(PRESETS[start] if start in PRESETS else (self.cfg.get('layout') or PRESETS[DEFAULT_LAYOUT]))
        self.make_menu()
        self.make_bars()
        self.op_done.connect(self.after_op)
        QtWidgets.QApplication.instance().focusChanged.connect(self.focus_changed)
        if self.cfg.get('geometry'):
            self.restoreGeometry(QtCore.QByteArray.fromBase64(self.cfg['geometry'].encode()))
        self.dock.setVisible(bool(self.cfg.get('tree', True)))
        self.statusBar().setVisible(bool(self.cfg.get('statusbar', True)))
        if self.cfg.get('ontop'):
            self.setWindowFlag(Qt.WindowStaysOnTopHint, True)
        self.set_font(self.cfg.get('font_pt', BASE_PT), save=False)

    # ---- 폴더 트리
    def make_tree(self):
        self.dock = QtWidgets.QDockWidget('폴더', self)
        self.dock.setFeatures(QtWidgets.QDockWidget.DockWidgetMovable | QtWidgets.QDockWidget.DockWidgetClosable)
        self.fsm = QtWidgets.QFileSystemModel(self)
        self.fsm.setFilter(QtCore.QDir.Dirs | QtCore.QDir.NoDotAndDotDot | QtCore.QDir.Drives)
        self.fsm.setRootPath('')
        self.tree = QtWidgets.QTreeView()
        self.tree.setModel(self.fsm); self.tree.setHeaderHidden(True)
        for c in (1, 2, 3):
            self.tree.hideColumn(c)
        self.tree.clicked.connect(lambda i: self.active and self.active.view.go(self.fsm.filePath(i)))
        self.dock.setWidget(self.tree)
        self.dock.setMinimumWidth(110)
        self.addDockWidget(Qt.LeftDockWidgetArea, self.dock)
        self.resizeDocks([self.dock], [240], Qt.Horizontal)

    def sync_tree(self, path):
        if self.dock.isVisible() and not self.tree.hasFocus():
            idx = self.fsm.index(path)
            if idx.isValid() and idx != self.tree.currentIndex():
                self.tree.setCurrentIndex(idx); self.tree.scrollTo(idx)

    # ---- 메뉴
    def make_menu(self):
        mb = self.menuBar()
        f = mb.addMenu('파일(&F)')
        f.addAction('창 복제 (N-dir 를 하나 더 열기)', self.clone_window)
        f.addAction('상태 열기… (*.ndir)', self.open_state)
        f.addAction('현재 상태 저장… (*.ndir)', self.save_state)
        if WIN:
            f.addAction('바탕 화면에 현재 상태 바로가기 만들기…', self.state_shortcut)
        f.addSeparator()
        if WIN:
            f.addAction('명령 프롬프트 (지금 폴더에서)', lambda: self.console('cmd'))
            f.addAction('PowerShell (지금 폴더에서)', lambda: self.console('powershell'))
            f.addAction('실행…', self.run_dialog)
        elif MAC:
            f.addAction('터미널 (지금 폴더에서)', lambda: self.active.view.terminal())
        f.addAction('찾기…', self.find, QtGui.QKeySequence('F3'))
        f.addSeparator()
        f.addAction('Finder 로 지금 폴더 열기' if MAC else '윈도우 탐색기로 지금 폴더 열기', lambda: self.active.view.reveal())
        f.addAction('목록 내보내기… (CSV)', self.export_list)
        f.addSeparator()
        f.addAction('다시 시작', self.restart, QtGui.QKeySequence('Alt+F11'))
        if WIN:
            f.addAction('관리자로 다시 시작', lambda: self.restart(admin=True))
        f.addAction('종료', self.close, QtGui.QKeySequence('Alt+F4'))
        av = lambda: self.active.view
        e = mb.addMenu('편집(&E)')
        e.addAction('창 옮기기·창 닫기 되돌리기', self.undo_layout, QtGui.QKeySequence('Ctrl+Z'))
        e.addSeparator()
        e.addAction('모두 선택\tCtrl+A', lambda: av().selectAll())
        e.addAction('선택 반전\tCtrl+Shift+A', lambda: av().invert_selection())
        e.addSeparator()
        e.addAction('잘라내기\tCtrl+X', lambda: av().copy(True))
        e.addAction('복사\tCtrl+C', lambda: av().copy())
        e.addAction('붙여넣기\tCtrl+V', lambda: av().paste())
        e.addAction('이름 바꾸기\tF2', lambda: av().rename())
        e.addAction('삭제 (휴지통)\tDel', lambda: av().delete())
        e.addSeparator()
        e.addAction('새 탭\tCtrl+T', lambda: self.active.add_tab(av().path))
        e.addAction('탭 복제\tCtrl+K', lambda: self.active.add_tab(av().path, av().sort_state()))
        e.addAction('고른 폴더를 새 탭에서 열기', lambda: [self.active.add_tab(x.path) for x in av().selected() if x.is_dir][:0])
        e.addAction('탭 닫기\tCtrl+W', lambda: self.active.close_tab(self.active.tabs.currentIndex()))
        e.addSeparator()
        e.addAction('폴더로 복사…\tAlt+K', lambda: av().send_to(False))
        e.addAction('폴더로 이동…\tAlt+M', lambda: av().send_to(True))
        e.addAction('경로 복사\tCtrl+Shift+C', lambda: av().copy_paths())
        m = mb.addMenu('배치(&L)')
        for name, node in PRESETS.items():
            a = m.addAction(name, lambda n=node: self.set_layout(n, keep=True))
            key = {'1창': 'Ctrl+1', '2창 (좌우)': 'Ctrl+2', '3창 (좌 1 + 우 2)': 'Ctrl+3', '4창 (2×2)': 'Ctrl+4'}.get(name)
            if key:
                a.setShortcut(QtGui.QKeySequence(key))
        m.addSeparator()
        m.addAction('창 추가하기 — 전체 오른쪽에 한 줄', lambda: self.add_edge(Qt.Horizontal))
        m.addAction('창 추가하기 — 전체 아래에 한 줄', lambda: self.add_edge(Qt.Vertical))
        m.addAction('활성 창 오른쪽에 붙이기', lambda: self.split(self.active, Qt.Horizontal), QtGui.QKeySequence('Ctrl+Shift+Right'))
        m.addAction('활성 창 아래에 붙이기', lambda: self.split(self.active, Qt.Vertical), QtGui.QKeySequence('Ctrl+Shift+Down'))
        m.addAction('활성 창 닫기', lambda: self.close_pane(self.active), QtGui.QKeySequence('Ctrl+Shift+W'))
        m.addAction('창 크기 고르게', self.equalize)
        m.addSeparator()
        m.addAction('현재 배치 저장…', self.save_layout)
        self.m_load, self.m_del = m.addMenu('저장한 배치 불러오기'), m.addMenu('저장한 배치 삭제')
        self.m_fav = mb.addMenu('즐겨찾기(&A)')
        v = mb.addMenu('보기(&V)')
        a = self.dock.toggleViewAction(); a.setText('폴더 트리'); a.setShortcuts([QtGui.QKeySequence('F9'), QtGui.QKeySequence('Ctrl+E')]); v.addAction(a)
        self.a_hidden = v.addAction('숨김 파일 표시', self.toggle_hidden); self.a_hidden.setCheckable(True)
        self.a_hidden.setChecked(bool(self.cfg['show_hidden']))
        v.addAction('모두 새로 고침', self.refresh_all, QtGui.QKeySequence('Ctrl+F5'))
        v.addSeparator()
        sm = v.addMenu('정렬 기준 (지금 쓰는 창)')
        sm.aboutToShow.connect(lambda: self.active.fill_sort(sm))
        cm = v.addMenu('열 표시')
        for c in COL_ORDER[1:]:
            a = cm.addAction(COLS[c]); a.setCheckable(True); a.setChecked(c not in self.cfg.get('hide_cols', []))
            a.toggled.connect(lambda on, c=c: self.toggle_col(c, on))
        v.addAction('폴더 크기 계산 (지금 쓰는 창)', lambda: av().calc_sizes(), QtGui.QKeySequence('Ctrl+F9'))
        v.addSeparator()
        a = v.addAction('상태 표시줄'); a.setCheckable(True); a.setChecked(bool(self.cfg.get('statusbar', True)))
        a.toggled.connect(lambda on: (self.cfg.__setitem__('statusbar', on), self.statusBar().setVisible(on)))
        v.addAction('전체 화면', self.toggle_full, QtGui.QKeySequence('F11'))
        v.addSeparator()
        nm = v.addMenu('새로 만들기')
        nm.addAction('폴더\tCtrl+Shift+N', lambda: av().new_folder())
        nm.addAction('텍스트 문서', lambda: av().new_file())
        v.addAction('터미널에서 열기', lambda: av().terminal())
        v.addAction('속성', lambda: av().properties())
        x = mb.addMenu('추가 기능(&X)')
        a = x.addAction('N-dir 를 항상 위에'); a.setCheckable(True); a.setChecked(bool(self.cfg.get('ontop')))
        a.toggled.connect(self.set_ontop)
        st = x.addMenu('시작할 때 창 배치'); grp = QtGui.QActionGroup(st)
        for key, name in [('last', '마지막으로 쓰던 상태 그대로')] + [(k, f'항상 {k}') for k in PRESETS]:
            a = st.addAction(name); a.setCheckable(True); a.setChecked(self.cfg.get('start', 'last') == key); grp.addAction(a)
            a.triggered.connect(lambda _=False, k=key: self.cfg.__setitem__('start', k))
        fm = x.addMenu('글자 크기')
        fm.addAction('크게', lambda: self.set_font(self.cfg.get('font_pt', BASE_PT) + 1)).setShortcuts([QtGui.QKeySequence('Ctrl++'), QtGui.QKeySequence('Ctrl+=')])
        fm.addAction('작게', lambda: self.set_font(self.cfg.get('font_pt', BASE_PT) - 1), QtGui.QKeySequence('Ctrl+-'))
        fm.addAction('기본 크기', lambda: self.set_font(BASE_PT), QtGui.QKeySequence('Ctrl+0'))
        a = x.addAction('확장자별 글자색'); a.setCheckable(True); a.setChecked(bool(self.cfg.get('use_colors', True)))
        a.toggled.connect(lambda on: (self.cfg.__setitem__('use_colors', on), [fv.viewport().update() for fv in self.findChildren(FileView)]))
        x.addSeparator()
        if WIN:
            self.a_auto = x.addAction('윈도우 시작할 때 N-dir 자동 실행'); self.a_auto.setCheckable(True)
            self.a_auto.setChecked(self.autostart_link().exists()); self.a_auto.triggered.connect(self.set_autostart)
            x.addAction('네트워크 드라이브 연결…', lambda: subprocess.Popen(['rundll32.exe', 'shell32.dll,SHHelpShortcuts_RunDLL', 'Connect']))
        x.addAction('설정 파일 열기 (색상 등)', lambda: (self.persist(), open_path(str(SETTINGS), self)))
        g = mb.addMenu('이동(&G)')
        for name, loc in (('바탕화면', QtCore.QStandardPaths.DesktopLocation), ('문서', QtCore.QStandardPaths.DocumentsLocation),
                          ('다운로드', QtCore.QStandardPaths.DownloadLocation)):
            p = QtCore.QStandardPaths.writableLocation(loc)
            g.addAction(name, lambda p=p: self.active.view.go(p))
        g.addSeparator()
        g.addAction(PC, lambda: self.active.view.go(PC))
        for d in QtCore.QDir.drives():
            p = d.absoluteFilePath()
            g.addAction(p.replace('/', '\\') if WIN else p, lambda p=p: self.active.view.go(p))
        h = mb.addMenu('정보(&H)')
        h.addAction('단축키 보기', self.show_keys, QtGui.QKeySequence('F1'))
        h.addAction(f'{APP} 정보', lambda: QtWidgets.QMessageBox.about(self, APP, f'{APP} {VERSION}\n\n탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램\n\n오류·개선 요청: {CONTACT}\n설정 위치: {DATA}\n\n이 프로그램은 Qt for Python(PySide6, LGPL v3)을 사용합니다.\n자세한 내용: 정보 > 오픈소스 라이선스'))
        h.addAction('오픈소스 라이선스', self.show_licenses)
        h.addSeparator()
        h.addAction('오류 보고…', lambda: self.feedback('오류 보고'))
        h.addAction('개선 제안…', lambda: self.feedback('개선 제안'))
        h.addAction(f'연락처: {CONTACT} (누르면 주소 복사)', self.copy_contact)
        self.fill_menus()

    def toggle_col(self, c, on):
        hide = set(self.cfg.get('hide_cols', []))
        hide.discard(c) if on else hide.add(c)
        self.cfg['hide_cols'] = sorted(hide)
        for fv in self.findChildren(FileView):
            fv.apply_cols()

    def toggle_full(self):
        if self.isFullScreen():
            self.showMaximized() if getattr(self, 'was_max', False) else self.showNormal()
        else:
            self.was_max = self.isMaximized()
            self.showFullScreen()

    def set_ontop(self, on):
        self.cfg['ontop'] = bool(on)
        self.setWindowFlag(Qt.WindowStaysOnTopHint, bool(on))
        self.show()                                                # 창 속성을 바꾸면 창이 숨겨지므로 다시 표시

    def set_font(self, pt, save=True):
        pt = max(7, min(int(pt), 16))
        app = QtWidgets.QApplication.instance()
        f = app.font(); f.setPointSize(pt); app.setFont(f)
        for wdg in app.allWidgets():
            wdg.setFont(f)
        if hasattr(self, 'mb'):
            self.mb_need = self.mb.sizeHint().width(); self.fit_top()
        if save:
            self.cfg['font_pt'] = pt

    def autostart_link(self):
        return Path(os.environ.get('APPDATA', '')) / 'Microsoft' / 'Windows' / 'Start Menu' / 'Programs' / 'Startup' / f'{APP}.lnk'

    def set_autostart(self, on):
        """윈도우 '시작프로그램' 폴더에 N-dir 바로가기를 만들거나 지움"""
        link = self.autostart_link()
        try:
            if on:
                err = make_shortcut(APP, None, ('Startup',))
                if err:
                    raise OSError(err)
            elif link.exists():
                link.unlink()
        except OSError as e:
            QtWidgets.QMessageBox.warning(self, APP, f'자동 실행 설정을 바꾸지 못했습니다.\n{e}')
        self.a_auto.setChecked(link.exists())

    def copy_contact(self):
        QtWidgets.QApplication.clipboard().setText(CONTACT)
        self.statusBar().showMessage(f'메일 주소를 복사했습니다: {CONTACT}', 4000)

    def feedback(self, kind):
        """오류 보고·개선 제안: 기본 메일 프로그램에 받는 사람·제목·기본 내용을 채운 새 메일을 엶(보내기는 사용자가 직접)"""
        import platform
        if kind == '오류 보고':
            body = ('■ 무엇을 하다가 생겼나요? (예: 아래 창에서 파일을 끌어다 놓았을 때)\n\n\n■ 어떻게 되었나요? (오류 창이 떴다면 그 문구)\n\n\n'
                    f'■ 화면 캡처나 오류 기록 파일을 붙여 주시면 빨리 고칠 수 있습니다.\n   오류 기록 위치: {DATA / "error.log"}\n\n')
        else:
            body = '■ 어떤 기능이 있으면 좋겠나요? / 무엇이 불편한가요?\n\n\n■ 지금은 어떻게 하고 계신가요?\n\n\n'
        body += f'────────\n{APP} {VERSION} / {platform.system()} {platform.release()} ({platform.version()})'
        q = QtCore.QUrlQuery()
        q.addQueryItem('subject', f'[{APP}] {kind}')
        q.addQueryItem('body', body)
        url = QtCore.QUrl(f'mailto:{CONTACT}'); url.setQuery(q)
        ok = QtGui.QDesktopServices.openUrl(url)
        if not ok:                                                 # 메일 프로그램이 없는 PC
            QtWidgets.QApplication.clipboard().setText(CONTACT)
            QtWidgets.QMessageBox.information(self, APP, f'메일 프로그램을 열지 못했습니다.\n아래 주소로 보내 주세요(주소를 복사해 두었습니다).\n\n{CONTACT}\n제목: [{APP}] {kind}')

    def show_licenses(self):
        """오픈소스 라이선스 고지와 전문 보기"""
        dlg = QtWidgets.QDialog(self); dlg.setWindowTitle(f'오픈소스 라이선스 — {APP}'); dlg.resize(760, 520)
        lay = QtWidgets.QVBoxLayout(dlg)
        box = QtWidgets.QPlainTextEdit(readOnly=True); lay.addWidget(box, 1)
        row = QtWidgets.QHBoxLayout(); lay.addLayout(row)

        def load(name):
            try:
                box.setPlainText((LICDIR / name).read_text(encoding='utf-8'))
            except OSError:
                box.setPlainText('N-dir 는 Qt for Python (PySide6, LGPL v3), Python (PSF License), PyInstaller, pywin32 를 사용합니다.\n'
                                 '라이선스 전문: https://www.gnu.org/licenses/lgpl-3.0.html  ·  https://www.gnu.org/licenses/gpl-3.0.html\n'
                                 f'(라이선스 파일을 찾지 못했습니다: {LICDIR / name})')
        for label, name in (('고지', 'NOTICE.txt'), ('LGPL v3 전문', 'LGPL-3.0.txt'), ('GPL v3 전문', 'GPL-3.0.txt')):
            b = QtWidgets.QPushButton(label); b.clicked.connect(lambda _=False, n=name: load(n)); row.addWidget(b)
        row.addStretch(1)
        if LICDIR.is_dir():
            b = QtWidgets.QPushButton('파일 위치 열기'); b.clicked.connect(lambda: open_path(str(LICDIR), dlg)); row.addWidget(b)
        b = QtWidgets.QPushButton('닫기'); b.clicked.connect(dlg.accept); row.addWidget(b)
        load('NOTICE.txt')
        dlg.exec()

    def organize_favorites(self):
        """즐겨찾기 구성: 순서 바꾸기(끌어서)·빼기"""
        dlg = QtWidgets.QDialog(self); dlg.setWindowTitle('즐겨찾기 구성'); dlg.resize(620, 380)
        lay = QtWidgets.QVBoxLayout(dlg)
        lay.addWidget(QtWidgets.QLabel('끌어서 순서를 바꿉니다. 빼려면 고른 뒤 [빼기] (폴더 자체는 지워지지 않음)'))
        lst = QtWidgets.QListWidget(); lst.addItems(self.cfg['favorites'])
        lst.setDragDropMode(QtWidgets.QAbstractItemView.InternalMove); lay.addWidget(lst, 1)
        row = QtWidgets.QHBoxLayout(); lay.addLayout(row)
        rm = QtWidgets.QPushButton('빼기'); rm.clicked.connect(lambda: [lst.takeItem(lst.row(i)) for i in lst.selectedItems()]); row.addWidget(rm)
        row.addStretch(1)
        bb = QtWidgets.QDialogButtonBox(QtWidgets.QDialogButtonBox.Ok | QtWidgets.QDialogButtonBox.Cancel); row.addWidget(bb)
        bb.accepted.connect(dlg.accept); bb.rejected.connect(dlg.reject)
        if dlg.exec() == QtWidgets.QDialog.Accepted:
            self.cfg['favorites'] = [lst.item(i).text() for i in range(lst.count())]
            self.fill_menus(); self.persist()

    def show_keys(self):
        keys = [('창·탭', [('Ctrl+T / Ctrl+K / Ctrl+W', '새 탭 / 탭 복제 / 탭 닫기(마지막 탭이면 창 닫기)'), ('Ctrl+Tab / Ctrl+Shift+Tab', '다음 탭 / 이전 탭'), ('Tab / Shift+Tab', '다음 창 / 이전 창'), ('Ctrl+Enter / Shift+Enter', '고른 폴더를 윈도우 탐색기 창 / 새 탭에서 열기'), ('Ctrl+Z', '창 옮기기·창 닫기 되돌리기'), ('Ctrl+Shift+→ / ↓', '지금 창 오른쪽 / 아래에 창 붙이기'),
                          ('Ctrl+Shift+W', '지금 창 닫기'), ('Ctrl+1 ~ Ctrl+4', '1창 / 2창 / 3창 / 4창 배치'), ('F9 또는 Ctrl+E / F11 (Esc 해제)', '폴더 트리 / 전체 화면')]),
                ('이동', [('Alt+← / Alt+→', '뒤로 / 앞으로'), ('Backspace', '상위 폴더'), ('Ctrl+L 또는 Alt+S / F4', '주소창 / 지나온 폴더 목록'), ('Ctrl+Q / F8', '즐겨찾기 메뉴 / 내 PC·드라이브 메뉴'), ('Ctrl+Shift+T', '고른 폴더를 새 탭에서'), ('Ctrl+D', '즐겨찾기에 추가'), ('F5 / Ctrl+F5', '새로 고침 / 모두 새로 고침')]),
                ('찾기·보기', [('Ctrl+F / Ctrl+M', '이름 필터 / 필터 켜기·지우기'), ('F3', '찾기(하위 폴더 포함)'), ('Ctrl+F9', '폴더 크기 계산'), ('Ctrl++ / Ctrl+- / Ctrl+0', '글자 크게 / 작게 / 기본')]),
                ('파일', [('Ctrl+C / X / V', '복사 / 잘라내기 / 붙여넣기'), ('F2', '이름 바꾸기'), ('Del / Shift+Del', '휴지통으로 / 완전 삭제'), ('Ctrl+N 또는 Ctrl+Shift+N', '새 폴더'), ('Alt+K / Alt+M', '다른 폴더로 복사 / 이동'), ('Alt+Enter', '속성'),
                          ('Ctrl+A / Ctrl+Shift+A', '모두 선택 / 선택 반전'), ('Ctrl+Shift+C', '경로 복사')])]
        html = ''.join(f'<h4>{t}</h4><table cellspacing="4">' + ''.join(f'<tr><td><b>{k}</b></td><td>&nbsp;&nbsp;{d}</td></tr>' for k, d in rows) + '</table>' for t, rows in keys)
        box = QtWidgets.QMessageBox(self); box.setWindowTitle(f'단축키 — {APP}'); box.setTextFormat(Qt.RichText); box.setText(html); box.exec()

    def fill_menus(self):
        self.m_load.clear(); self.m_del.clear(); self.m_fav.clear()
        for name in self.cfg['layouts']:
            self.m_load.addAction(name, lambda n=name: self.set_layout(self.cfg['layouts'][n]))
            self.m_del.addAction(name, lambda n=name: self.del_layout(n))
        for m in (self.m_load, self.m_del):
            m.setEnabled(bool(self.cfg['layouts']))
        self.m_fav.addAction('현재 폴더를 즐겨찾기에 추가', lambda: self.add_favorite(self.active.view.path), QtGui.QKeySequence('Ctrl+D'))
        rm = self.m_fav.addMenu('즐겨찾기에서 빼기'); rm.setEnabled(bool(self.cfg['favorites']))
        self.m_fav.addAction('즐겨찾기 구성… (순서 바꾸기)', self.organize_favorites).setEnabled(bool(self.cfg['favorites']))
        self.m_fav.addSeparator()
        for p in self.cfg['favorites']:
            self.m_fav.addAction(os.path.basename(p) or p, lambda p=p: self.active.view.go(p)).setToolTip(p)
            rm.addAction(p, lambda p=p: self.del_favorite(p))
        self.m_fav.setToolTipsVisible(True)

    def add_favorite(self, path):
        if path not in self.cfg['favorites']:
            self.cfg['favorites'].append(path); self.fill_menus(); self.persist()

    def del_favorite(self, path):
        self.cfg['favorites'].remove(path); self.fill_menus(); self.persist()

    def toggle_hidden(self):
        self.cfg['show_hidden'] = self.a_hidden.isChecked(); self.refresh_all()

    def refresh_all(self):
        for v in self.findChildren(FileView):
            v.reload()

    # ---- 배치: 나누기·닫기·저장
    def panes(self):
        return [p for p in self.root.findChildren(Pane) if not getattr(p, 'dead', False)]

    def pane_order(self, w=None):
        """화면에 놓인 순서(왼쪽→오른쪽, 위→아래로 묶음 순서대로)의 탐색창 목록"""
        w = self.top if w is None else w
        if isinstance(w, Pane):
            return [w]
        return [p for i in range(w.count()) for p in self.pane_order(w.widget(i))]

    def next_pane(self, step=1):
        order = self.pane_order()
        if len(order) > 1 and self.active in order:
            nxt = order[(order.index(self.active) + step) % len(order)]
            nxt.view.setFocus(); self.set_active(nxt)

    def pane_of(self, w):
        while w is not None and not isinstance(w, Pane):
            w = w.parentWidget()
        return w

    def set_active(self, pane):
        if pane is self.active or pane is None:
            return
        old, self.active = self.active, pane
        for p in (old, pane):
            try:
                if p is not None:
                    p.setProperty('active', p is pane)
                    for x in (p, p.head, p.foot):
                        x.style().unpolish(x); x.style().polish(x)
            except RuntimeError:
                pass
        if pane.view is not None:
            self.setWindowTitle(f'{pane.view.path} — {APP}')
            self.sync_tree(pane.view.path); self.sync_status()

    def focus_changed(self, _old, new):
        p = self.pane_of(new)
        if p is not None and p in self.panes():
            self.set_active(p)

    def split(self, pane, orient, path=None, before=False, new=None):
        """pane 의 오른쪽(가로)·아래(세로)에 탐색창을 붙임. before=True 면 왼쪽·위에. new 를 주면 새로 만들지 않고 그 창을 붙임(창 옮기기)"""
        if pane is None:
            return None
        if new is None:
            new = Pane(self, [{'path': path or pane.view.path}])
            new.setParent(self.root)
        parent = pane.parentWidget()
        if isinstance(parent, QtWidgets.QSplitter) and parent.orientation() == orient:
            i, sizes = parent.indexOf(pane), parent.sizes()
            parent.insertWidget(i if before else i + 1, new)
            half = max(sizes[i] // 2, 1)
            parent.setSizes(sizes[:i] + [half, sizes[i] - half] + sizes[i + 1:])
        else:
            sp = self.new_splitter(orient, parent)
            if isinstance(parent, QtWidgets.QSplitter):
                i, sizes = parent.indexOf(pane), parent.sizes()
                parent.insertWidget(i, sp)                         # 원래 창 자리에 새 묶음을 끼우고, 원래 창을 그 안으로 옮김
                sp.addWidget(pane); sp.insertWidget(0 if before else 1, new)
                parent.setSizes(sizes)
            else:
                self.rl.removeWidget(pane); self.rl.addWidget(sp)
                sp.addWidget(pane); sp.insertWidget(0 if before else 1, new)
                self.top = sp
            pane.show()
            sp.setSizes([10000, 10000])
        new.show()
        new.view.setFocus()
        self.set_active(new)
        return new

    def add_edge(self, orient):
        """배치 전체의 오른쪽(가로)·아래(세로) 끝에 탐색창 한 줄을 붙임"""
        path = self.active.view.path if self.active else self.home
        new = Pane(self, [{'path': path}])
        new.setParent(self.root)
        top = self.top
        if isinstance(top, QtWidgets.QSplitter) and top.orientation() == orient:
            sizes = top.sizes()
            top.addWidget(new)
            top.setSizes(sizes + [max(sum(sizes) // max(len(sizes), 1), 1)])
        else:
            sp = self.new_splitter(orient)
            self.rl.removeWidget(top); self.rl.addWidget(sp)
            sp.addWidget(top); sp.addWidget(new)
            top.show()
            n = self.count_along(top, orient)
            sp.setSizes([10000 * n, 10000])
            self.top = sp
        new.view.setFocus(); self.set_active(new)
        return new

    def count_along(self, w, orient):
        """w 안에 orient 방향으로 창이 몇 줄 있는지(새 줄을 기존 줄과 같은 크기로 넣기 위함)"""
        if not isinstance(w, QtWidgets.QSplitter):
            return 1
        ns = [self.count_along(w.widget(i), orient) for i in range(w.count())]
        return sum(ns) if w.orientation() == orient else max(ns)

    # ---- 위쪽 도구줄(배치 단추)·아래쪽 상태줄
    def make_bars(self):
        # 배치 단추·창 추가는 메뉴(배치/즐겨찾기/보기/이동)와 같은 줄의 오른쪽 끝에 둠(위쪽 공간을 한 줄로 줄임)
        box = QtWidgets.QWidget(); h = QtWidgets.QHBoxLayout(box); h.setContentsMargins(0, 0, 6, 0); h.setSpacing(0)
        for name, node in PRESETS.items():
            b = QtWidgets.QToolButton(icon=layout_icon(node), toolTip=f'배치: {name}', autoRaise=True, focusPolicy=Qt.NoFocus)
            b.setIconSize(QtCore.QSize(18, 18)); b.clicked.connect(lambda _=False, n=node: self.set_layout(n, keep=True)); h.addWidget(b)
            self.preset_btns = getattr(self, 'preset_btns', []) + [b]
        h.addSpacing(8)
        b = QtWidgets.QToolButton(text=' 창 추가', icon=ico('addpane'), toolButtonStyle=Qt.ToolButtonTextBesideIcon, autoRaise=True,
                                  popupMode=QtWidgets.QToolButton.InstantPopup, focusPolicy=Qt.NoFocus,
                                  toolTip='창 추가하기 — 지금 쓰는 창(초록 테두리)의 위·아래·왼쪽·오른쪽 중 붙일 자리를 고름')
        b.setIconSize(QtCore.QSize(18, 18)); b.setMenu(SplitPicker(self, lambda: self.active, b)); h.addWidget(b)
        mb = self.menuBar()
        mb.setSizePolicy(QtWidgets.QSizePolicy.Maximum, QtWidgets.QSizePolicy.Preferred)
        line = QtWidgets.QWidget(); line.setObjectName('topline')
        self.add_btn, self.topline = b, line
        line.installEventFilter(self)
        hl = QtWidgets.QHBoxLayout(line); hl.setContentsMargins(0, 0, 0, 0); hl.setSpacing(0)
        hl.addWidget(mb); hl.addStretch(1); hl.addWidget(box)
        if MAC:
            mb.setNativeMenuBar(False)                             # 맥에서도 메뉴를 창 안에 둠(윈도우와 같은 모양)
        self.setMenuWidget(line)
        self.mb = mb
        self.mb_need = mb.sizeHint().width()                  # 창이 좁아져도 메뉴 이름은 전부 보이게(오른쪽 배치 단추가 먼저 가려짐)
        sb = self.statusBar()
        self.s_sel, self.s_disk = QtWidgets.QLabel(), QtWidgets.QLabel()
        sb.addWidget(self.s_sel, 1); sb.addPermanentWidget(self.s_disk)
        sb.addPermanentWidget(QtWidgets.QLabel(f"{os.environ.get('USERNAME') or os.environ.get('USER') or ''}  "))
        self.sync_status()

    def eventFilter(self, obj, ev):
        if obj is getattr(self, 'topline', None) and ev.type() == QtCore.QEvent.Resize:
            self.fit_top()
        return super().eventFilter(obj, ev)

    def fit_top(self):
        """창이 좁으면 메뉴 이름을 가리지 않도록 오른쪽 단추를 줄임: 먼저 '창 추가' 글자, 그다음 배치 단추"""
        room = self.topline.width() - self.mb_need - 12
        presets = sum(b.sizeHint().width() for b in self.preset_btns) + 8
        self.add_btn.setToolButtonStyle(Qt.ToolButtonTextBesideIcon)
        full = self.add_btn.sizeHint().width()
        self.add_btn.setToolButtonStyle(Qt.ToolButtonTextBesideIcon if room >= presets + full else Qt.ToolButtonIconOnly)
        show = room >= presets + self.add_btn.sizeHint().width()
        for b in self.preset_btns:
            b.setVisible(show)
        self.add_btn.setVisible(room >= self.add_btn.sizeHint().width())   # 아주 좁으면 메뉴에 자리를 다 내줌(그래도 모자라면 메뉴 끝에 » 가 생김)

    def sync_status(self, sel=None, disk=True):
        """맨 아래 상태줄. disk=False 면 선택 정보만 고침(여유 공간은 폴더를 옮길 때만 다시 확인)"""
        if not hasattr(self, 's_sel') or self.active is None or self.active.view is None:
            return
        v = self.active.view
        sel = v.selected() if sel is None else sel
        if len(sel) == 1:
            e = sel[0]
            txt = f'  항목 유형: {kind_text(e)}   ·   {e.name}' + ('' if e.is_dir else f'   ·   {e.size:,}바이트')
        else:
            txt = f'  {v.path}'
        if txt != self.s_sel.text():
            self.s_sel.setText(txt)
        if not disk:
            return
        txt = ''
        if v.path != PC:
            drv = os.path.splitdrive(v.path)[0] or ('/' if not WIN else v.path)
            hit = self.disk_cache.get(drv)
            if hit is None or time.time() - hit[0] > 15:
                try:
                    u = shutil.disk_usage(v.path)
                    hit = (time.time(), f'{drv}   여유: {u.free / 2**30:,.0f}GB / {u.total / 2**30:,.0f}GB   ')
                except OSError:
                    hit = (time.time(), '')
                self.disk_cache[drv] = hit
            txt = hit[1]
        if txt != self.s_disk.text():
            self.s_disk.setText(txt)

    def new_splitter(self, orient, parent=None):
        sp = QtWidgets.QSplitter(orient, parent or self.root)
        sp.setChildrenCollapsible(False); sp.setHandleWidth(8)
        return sp

    def close_pane(self, pane):
        if pane is None or len(self.panes()) <= 1:
            return
        self.remember('창 닫기')
        parent = pane.parentWidget()
        pane.dead = True
        pane.setParent(None); pane.deleteLater()
        self.collapse(parent)
        if self.active is pane:
            self.active = None
            self.set_active(self.panes()[0]); self.active.view.setFocus()

    def edge_extent(self, src, side):
        """전체 끝에 길게 붙일 때 그 창의 폭(좌우)·높이(상하): 지금 크기를 유지하되 화면의 15~60% 범위"""
        horiz = side in ('left', 'right')
        total = self.root.width() if horiz else self.root.height()
        return int(max(total * 0.15, min(src.width() if horiz else src.height(), total * 0.6)))

    def show_edge(self, side):
        """끄는 동안 '전체 끝에 길게 붙이기' 자리를 초록색으로 미리 보여 줌. side=None 이면 지움"""
        g = getattr(self, 'edge_ghost', None)
        if g is None:
            g = self.edge_ghost = QtWidgets.QLabel(self.root); g.setObjectName('ghost'); g.setAlignment(Qt.AlignCenter)
            g.setAttribute(Qt.WA_TransparentForMouseEvents); g.setWordWrap(True); g.hide()
        src = self.drag_pane
        if not side or src is None:
            return g.hide()
        w, h, n = self.root.width(), self.root.height(), self.edge_extent(src, side)
        g.setGeometry({'left': QtCore.QRect(0, 0, n, h), 'right': QtCore.QRect(w - n, 0, n, h),
                       'up': QtCore.QRect(0, 0, w, n), 'down': QtCore.QRect(0, h - n, w, n)}[side])
        g.setText({'left': '전체 왼쪽 끝에\n길게 붙이기', 'right': '전체 오른쪽 끝에\n길게 붙이기', 'up': '전체 위쪽 끝에 길게 붙이기', 'down': '전체 아래쪽 끝에 길게 붙이기'}[side])
        g.raise_(); g.show()

    def move_edge(self, src, side):
        """탐색창 src 를 화면 전체의 왼쪽·오른쪽(위아래로 긴 창) 또는 위·아래(좌우로 긴 창) 끝으로 옮김. 폭/높이는 지금 크기를 유지"""
        if src not in self.panes() or len(self.panes()) < 2:
            return
        orient, before = (Qt.Horizontal if side in ('left', 'right') else Qt.Vertical), side in ('left', 'up')
        top = self.top
        if isinstance(top, QtWidgets.QSplitter) and top.orientation() == orient and top.indexOf(src) == (0 if before else top.count() - 1):
            return                                                 # 이미 그 자리에 길게 붙어 있음
        keep = self.edge_extent(src, side)
        self.remember('창 옮기기')
        parent = src.parentWidget()
        src.setParent(self.root); src.hide()
        self.collapse(parent)
        top = self.top
        total = self.root.width() if orient == Qt.Horizontal else self.root.height()
        if isinstance(top, QtWidgets.QSplitter) and top.orientation() == orient:
            sizes = top.sizes()
            scale = max(total - keep, 1) / max(sum(sizes), 1)
            top.insertWidget(0 if before else top.count(), src)
            rest = [max(int(x * scale), 1) for x in sizes]
            top.setSizes([keep] + rest if before else rest + [keep])
        else:
            sp = self.new_splitter(orient)
            self.rl.removeWidget(top); self.rl.addWidget(sp)
            sp.addWidget(top); sp.insertWidget(0 if before else 1, src)
            top.show()
            sp.setSizes([keep, total - keep] if before else [total - keep, keep])
            self.top = sp
        src.show()
        src.view.setFocus(); self.set_active(src)

    def remember(self, what):
        self.undo.append((what, self.node_of(self.top)))
        del self.undo[:-20]

    def undo_layout(self):
        """Ctrl+Z: 마지막 창 옮기기·창 닫기를 되돌림(그 직전의 배치·폴더·탭으로)"""
        if not self.undo:
            return self.statusBar().showMessage('되돌릴 창 옮기기·창 닫기가 없습니다.', 3000)
        what, node = self.undo.pop()
        self.set_layout(node)
        self.statusBar().showMessage(f'되돌렸습니다: {what}' + (f'  (더 되돌릴 수 있음: {len(self.undo)}번)' if self.undo else ''), 4000)

    def move_pane(self, src, dst, side):
        """탐색창 src 를 dst 의 옆(left/right/up/down)으로 옮기거나, 두 창의 자리를 서로 바꿈(swap)"""
        if src is dst or src not in self.panes() or dst not in self.panes():
            return
        self.remember('창 옮기기')
        if side == 'swap':
            p1, p2 = src.parentWidget(), dst.parentWidget()
            s1, s2 = p1.sizes(), p2.sizes()
            hold = QtWidgets.QWidget(p1)                           # src 자리를 잠시 맡아 둘 빈 칸
            p1.insertWidget(p1.indexOf(src), hold)
            p2.insertWidget(p2.indexOf(dst), src)
            p1.insertWidget(p1.indexOf(hold), dst)
            hold.setParent(None); hold.deleteLater()
            p1.setSizes(s1)
            if p2 is not p1:
                p2.setSizes(s2)
            src.show(); dst.show()
        else:
            parent = src.parentWidget()
            src.setParent(self.root); src.hide()                   # 원래 자리에서 떼어 내고
            self.collapse(parent)
            self.split(dst, Qt.Horizontal if side in ('left', 'right') else Qt.Vertical, before=side in ('left', 'up'), new=src)
        src.view.setFocus(); self.set_active(src)

    def collapse(self, parent):
        """창이 빠져나간 묶음 정리: 하나만 남았으면 묶음을 풀어 그 하나를 위로 올림"""
        if isinstance(parent, QtWidgets.QSplitter) and parent.count() == 1:
            child, grand = parent.widget(0), parent.parentWidget()
            if isinstance(grand, QtWidgets.QSplitter):
                i, sizes = grand.indexOf(parent), grand.sizes()
                grand.insertWidget(i, child)
                parent.setParent(None)
                grand.setSizes(sizes)
            else:
                self.rl.removeWidget(parent); self.rl.addWidget(child)
                self.top = child
            child.show()
            parent.setParent(None); parent.deleteLater()

    def equalize(self):
        for sp in self.root.findChildren(QtWidgets.QSplitter):
            sp.setSizes([10000] * sp.count())

    def node_of(self, w):
        if isinstance(w, Pane):
            return w.state()
        return {'type': 'split', 'orient': 'h' if w.orientation() == Qt.Horizontal else 'v', 'sizes': w.sizes(),
                'children': [self.node_of(w.widget(i)) for i in range(w.count())]}

    def build(self, node, paths):
        if node.get('type') == 'split' and node.get('children'):
            sp = self.new_splitter(Qt.Horizontal if node.get('orient') == 'h' else Qt.Vertical)
            for c in node['children']:
                sp.addWidget(self.build(c, paths))
            sizes = node.get('sizes')
            sp.setSizes(sizes if sizes and len(sizes) == sp.count() else [10000] * sp.count())
            return sp
        tabs = node.get('tabs') or [paths.pop(0) if paths else {'path': self.home}]
        pane = Pane(self, tabs, node.get('current', 0))
        pane.setParent(self.root)
        return pane

    def set_layout(self, node, keep=False):
        """배치를 통째로 바꿈. keep=True 면 지금 열려 있는 폴더들을 새 배치의 창에 차례로 넣음"""
        if keep:
            paths = [{'path': p.view.path, 'sort': p.view.sort_state()} for p in self.panes()]
        else:                                                      # 폴더가 정해지지 않은 창은 서로 다른 곳에서 시작(같은 폴더가 여러 창에 겹쳐 보이지 않게)
            sp_ = QtCore.QStandardPaths
            paths = [{'path': sp_.writableLocation(k)} for k in (sp_.DesktopLocation, sp_.DocumentsLocation, sp_.DownloadLocation)] + [{'path': PC}]
        old, self.active = self.top, None
        self.top = self.build(node, paths)
        if old is not None:
            for p in old.findChildren(Pane) + ([old] if isinstance(old, Pane) else []):
                p.dead = True
            self.rl.removeWidget(old); old.setParent(None); old.deleteLater()
        self.rl.addWidget(self.top)
        first = self.panes()[0]
        self.set_active(first); first.view.setFocus()

    def save_layout(self):
        name, ok = QtWidgets.QInputDialog.getText(self, APP, '배치 이름 (같은 이름이면 덮어씀):')
        if ok and name.strip():
            self.cfg['layouts'][name.strip()] = self.node_of(self.top)
            self.fill_menus(); self.persist()

    def del_layout(self, name):
        self.cfg['layouts'].pop(name, None); self.fill_menus(); self.persist()

    # ---- 파일 작업 실행(다른 스레드에서: 큰 복사 중에도 화면이 멈추지 않게)
    def run_op(self, func, srcs, dst, flags):
        hwnd = int(self.winId()) if WIN else 0

        touched = {os.path.normcase(os.path.normpath(dst))} if dst else set()
        if func != FO_COPY:                                        # 복사는 원본 폴더가 바뀌지 않음
            touched |= {os.path.normcase(os.path.dirname(os.path.normpath(x))) for x in srcs}

        def work():
            if WIN:
                err = shell_op(func, srcs, dst, flags, hwnd)
            else:
                with OP_LOCK:                                      # 맥·리눅스: 한 번에 하나씩(새 이름 정하기가 겹치지 않게)
                    err = shell_op(func, srcs, dst, flags, hwnd)
            self.op_done.emit(err, touched)
        threading.Thread(target=work, daemon=True).start()

    def after_op(self, err, touched):
        for v in self.findChildren(FileView):                      # 관련된 폴더를 보고 있는 창만 다시 읽음(전부 다시 읽지 않음)
            if os.path.normcase(v.path) in touched or any(os.path.normcase(os.path.dirname(v.path)) == t for t in touched):
                v.reload()
        self.disk_cache.clear(); self.sync_status()
        if err:
            QtWidgets.QMessageBox.warning(self, APP, err)

    # ---- 파일 메뉴
    def here(self):
        """지금 쓰는 창의 폴더('내 PC' 면 내 폴더)"""
        p = self.active.view.path if self.active else self.home
        return p if p != PC and os.path.isdir(p) else self.home

    def clone_window(self):
        self.persist()
        subprocess.Popen(self_cmd())

    def state_data(self):
        return {'app': APP, 'layout': self.node_of(self.top), 'tree': self.dock.isVisible()}

    def load_state(self, path):
        try:
            d = json.loads(Path(path).read_text(encoding='utf-8'))
            self.set_layout(d['layout'])
            self.dock.setVisible(bool(d.get('tree', self.dock.isVisible())))
        except (OSError, ValueError, KeyError, TypeError) as e:
            QtWidgets.QMessageBox.warning(self, APP, f'상태 파일을 열 수 없습니다.\n{path}\n\n{type(e).__name__}: {e}')

    def open_state(self):
        path, _ = QtWidgets.QFileDialog.getOpenFileName(self, '상태 열기', str(DATA), 'N-dir 상태 (*.ndir)')
        if path:
            self.load_state(path)

    def save_state(self):
        path, _ = QtWidgets.QFileDialog.getSaveFileName(self, '현재 상태 저장', str(DATA / '내 상태.ndir'), 'N-dir 상태 (*.ndir)')
        if path:
            path = path if path.lower().endswith('.ndir') else path + '.ndir'
            try:
                Path(path).write_text(json.dumps(self.state_data(), ensure_ascii=False, indent=1), encoding='utf-8')
            except OSError as e:
                QtWidgets.QMessageBox.warning(self, APP, f'저장할 수 없습니다.\n{e}')

    def state_shortcut(self):
        """지금 배치·폴더를 상태 파일로 저장하고, 그 상태로 N-dir 를 여는 바로가기를 바탕화면에 만듦"""
        name, ok = QtWidgets.QInputDialog.getText(self, APP, '바로가기 이름 (바탕화면에 "N-dir - 이름" 으로 만들어짐):')
        name = re.sub(r'[\\/:*?"<>|]', ' ', name).strip()
        if not ok or not name:
            return
        folder = DATA / '상태'
        try:
            folder.mkdir(parents=True, exist_ok=True)
            f = folder / f'{name}.ndir'
            f.write_text(json.dumps(self.state_data(), ensure_ascii=False, indent=1), encoding='utf-8')
        except OSError as e:
            return QtWidgets.QMessageBox.warning(self, APP, f'저장할 수 없습니다.\n{e}')
        err = make_shortcut(f'{APP} - {name}', f, ('Desktop',)) if WIN else '윈도우에서만 만들 수 있습니다.'
        QtWidgets.QMessageBox.information(self, APP, err or f'바탕화면에 "{APP} - {name}" 바로가기를 만들었습니다.\n이 바로가기로 열면 지금의 창 배치와 폴더로 시작합니다.')

    def console(self, kind):
        if not WIN:
            return
        cmd = ['cmd.exe'] if kind == 'cmd' else ['powershell.exe', '-NoExit']
        subprocess.Popen(cmd, cwd=self.here(), creationflags=0x10)   # 새 콘솔 창

    def run_dialog(self):
        if WIN:                                                    # 윈도우의 '실행'(Win+R) 창
            subprocess.Popen(['explorer.exe', 'shell:::{2559a1f2-21d7-11d4-bdaf-00c04f60b9f0}'])

    def find(self):
        dlg = FindDialog(self, self.here())
        dlg.setAttribute(Qt.WA_DeleteOnClose); dlg.show()

    def export_list(self):
        """지금 쓰는 창에 보이는 목록(필터·정렬 적용된 그대로)을 CSV 로 저장"""
        v = self.active.view
        base = re.sub(r'[\\/:*?"<>|]', ' ', os.path.basename(v.path) or v.path).strip() or '목록'
        path, _ = QtWidgets.QFileDialog.getSaveFileName(self, '목록 내보내기', os.path.join(self.here(), f'{base}_목록.csv'), 'CSV (*.csv)')
        if not path:
            return
        import csv
        try:
            with open(path, 'w', encoding='utf-8-sig', newline='') as fh:
                wr = csv.writer(fh)
                wr.writerow(['이름', '크기(바이트)', '종류', '수정한 날짜', '경로'])
                for r, e in enumerate(v.model_.rows):
                    wr.writerow([e.name, 'n/a' if e.is_dir else e.size, v.model_.data(v.model_.index(r, 2)), v.model_.data(v.model_.index(r, 3)) or 'n/a', e.path])
        except OSError as e:
            QtWidgets.QMessageBox.warning(self, APP, f'저장할 수 없습니다.\n{e}')

    def restart(self, admin=False):
        self.persist()
        cmd = self_cmd()
        if admin and WIN:
            rc = ctypes.windll.shell32.ShellExecuteW(None, 'runas', cmd[0], ' '.join(chr(34) + a + chr(34) for a in cmd[1:]), str(HERE), 1)
            if rc <= 32:                                           # 권한 요청을 취소했거나 실패 → 지금 창을 그대로 둠
                return
        else:
            subprocess.Popen(cmd)
        QtWidgets.QApplication.instance().quit()

    # ---- 종료·저장
    def persist(self):
        self.cfg['layout'] = self.node_of(self.top)
        self.cfg['geometry'] = bytes(self.saveGeometry().toBase64()).decode()
        self.cfg['tree'] = self.dock.isVisible()
        save_settings(self.cfg)

    def closeEvent(self, ev):
        self.persist()
        super().closeEvent(ev)


STYLE = f"""
QFrame#pane {{ border: 2px solid #8E99A5; background: white; }}
QFrame#head {{ background: #D5DCE4; border-bottom: 1px solid #A9B3BE; }}
QFrame#pane[active="true"] QFrame#head {{ background: #8FD0C1; border-bottom: 1px solid {GREEN}; }}
QFrame#pane[active="true"] {{ border: 2px solid {GREEN}; }}
QLabel#status {{ color: #444; padding: 1px 4px; }}
QFrame#foot {{ background: #E3E7EC; border-top: 1px solid #A9B3BE; }}
QFrame#pane[active="true"] QFrame#foot {{ background: {PALE}; }}
QLabel#ghost {{ background: rgba(0, 145, 120, 110); border: 3px solid {GREEN}; color: white; font-size: 18pt; font-weight: bold; }}
QLabel#pickhead {{ font-weight: bold; color: {DARK}; }}
QLabel#pickmid {{ background: #F1F1F1; border: 2px solid #9AA7B4; color: #444; }}
QToolButton#pickbtn:hover {{ background: {PALE}; border: 1px solid {GREEN}; }}
QToolButton#tabx {{ padding: 0px; margin-left: 4px; border: none; border-radius: 3px; }}
QToolButton#tabx:hover {{ background: #E57373; }}
QTabBar::tab {{ padding: 3px 6px 3px 10px; border: 1px solid #C8C8C8; border-bottom: none; border-top: 3px solid transparent; background: #ECECEC; }}
QTabBar::tab:selected {{ background: white; border-top: 3px solid {ORANGE}; }}
QToolButton#addstrip {{ background: #E4E4E4; color: #666; font-weight: bold; border: none; padding: 0; }}
QToolButton#addstrip:hover {{ background: {GREEN}; color: white; }}
QStatusBar {{ background: #F3F3F3; }}
QMenuBar {{ background: transparent; spacing: 0px; }}
QMenuBar::item {{ padding: 4px 6px; margin: 0px; background: transparent; border-radius: 3px; }}
QMenuBar::item:selected, QMenuBar::item:pressed {{ background: {PALE}; }}
QTreeView {{ border: none; }}
QTreeView::item:selected {{ background: {PALE}; color: black; }}
QTreeView::item:selected:active {{ background: {GREEN}; color: white; }}
QSplitter::handle {{ background: #F4F5F7; }}
QSplitter::handle:hover {{ background: {GREEN}; }}
QToolButton {{ padding: 2px 5px; }}
"""


def self_cmd():
    """이 프로그램을 다시 띄우는 명령(실행 파일 + 인수)"""
    if FROZEN:
        return [sys.executable]
    exe = Path(sys.executable).with_name('pythonw.exe') if WIN else Path(sys.executable)
    return [str(exe if exe.exists() else sys.executable), str(Path(__file__).resolve())]


def make_shortcut(name=APP, extra=None, places=('Desktop', 'Programs')):
    """바로가기 만들기. 기본은 바탕화면과 시작 메뉴(시작 메뉴에 있어야 윈도우 검색에 나옴). extra: 덧붙일 인수(상태 파일 등) → 오류 문구('' 이면 성공)"""
    cmdline = self_cmd() + ([str(extra)] if extra else [])
    exe, arg = cmdline[0], ' '.join(chr(34) + a + chr(34) for a in cmdline[1:])
    icon = (exe if FROZEN else str(ICON)) + ',0' if (FROZEN or ICON.exists()) else 'explorer.exe,0'
    q = lambda v: "'" + str(v).replace("'", "''") + "'"
    cmd = ("foreach ($k in " + ','.join(q(k) for k in places) + ") { $d = [Environment]::GetFolderPath($k); "
           "$s = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $d " + q(name + '.lnk') + ")); "
           f"$s.TargetPath = {q(exe)}; $s.Arguments = {q(arg)}; "
           f"$s.WorkingDirectory = {q(HERE)}; $s.IconLocation = {q(icon)}; $s.Description = {q(APP + ' 파일 탐색기')}; $s.Save() }}")
    r = subprocess.run(['powershell', '-NoProfile', '-Command', cmd], capture_output=True, creationflags=0x08000000 if WIN else 0)
    out = (r.stdout + r.stderr).decode('cp949', 'replace').strip()
    print(out or f"바로가기를 만들었습니다: {name}")
    return out


def setup_dialog(app):
    """설치 마무리 창(설치.bat 이 부름): 바로가기를 어디에 만들지 고르게 함 → 고른 대로 만들고, 원하면 바로 실행"""
    dlg = QtWidgets.QDialog(); dlg.setWindowTitle(f'{APP} {VERSION} 설치')
    lay = QtWidgets.QVBoxLayout(dlg); lay.setContentsMargins(22, 18, 22, 16); lay.setSpacing(10)
    head = QtWidgets.QLabel(f'<b>{APP} {VERSION}</b> 설치가 거의 끝났습니다.<br>바로가기를 어디에 만들지 골라 주세요.'); lay.addWidget(head)
    c_desk = QtWidgets.QCheckBox('바탕화면에 바로가기 만들기'); c_desk.setChecked(True)
    c_menu = QtWidgets.QCheckBox('시작 메뉴에 등록 (윈도우 검색에서 "N-dir" 로 찾을 수 있게 됨)'); c_menu.setChecked(True)
    c_run = QtWidgets.QCheckBox('설치를 마치면 N-dir 바로 실행'); c_run.setChecked(True)
    for c in (c_desk, c_menu, c_run):
        lay.addWidget(c)
    note = QtWidgets.QLabel('이전 버전을 쓰던 경우 즐겨찾기·창 배치 등 내 설정은 그대로 유지됩니다.'); note.setStyleSheet('color: #666;'); lay.addWidget(note)
    bb = QtWidgets.QDialogButtonBox(QtWidgets.QDialogButtonBox.Ok); bb.button(QtWidgets.QDialogButtonBox.Ok).setText('완료'); lay.addWidget(bb)
    bb.accepted.connect(dlg.accept)
    dlg.exec()                                                     # 창을 그냥 닫아도 고른 대로 진행
    places = [k for k, c in (('Desktop', c_desk), ('Programs', c_menu)) if c.isChecked()]
    err = make_shortcut(APP, None, tuple(places)) if places and WIN else ''
    if err:
        QtWidgets.QMessageBox.warning(None, APP, f'바로가기를 만들지 못했습니다.\n{err}')
    if c_run.isChecked():
        subprocess.Popen(self_cmd())
    return places, c_run.isChecked()


def excepthook(tp, val, tb):
    text = ''.join(traceback.format_exception(tp, val, tb))
    try:
        DATA.mkdir(parents=True, exist_ok=True)
        with open(DATA / 'error.log', 'a', encoding='utf-8') as f:
            f.write(time.strftime('%Y-%m-%d %H:%M:%S\n') + text + '\n')
    except OSError:
        pass
    if QtWidgets.QApplication.instance():
        QtWidgets.QMessageBox.critical(None, APP, f'오류가 발생했습니다(프로그램은 계속 실행됩니다).\n기록: {DATA / "error.log"}\n\n' + text[-800:])


def main():
    if '--shortcut' in sys.argv:
        return make_shortcut()
    if WIN:
        ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID('ndir.fileexplorer')
    app = QtWidgets.QApplication(sys.argv)
    app.setApplicationName(APP)
    if WIN:
        app.setFont(QtGui.QFont('맑은 고딕', 9))
    app.setStyleSheet(STYLE)
    icon = ICON if (WIN or not ICON_PNG.exists()) else ICON_PNG
    if icon.exists():
        app.setWindowIcon(QtGui.QIcon(str(icon)))
    sys.excepthook = excepthook
    if '--setup' in sys.argv:
        setup_dialog(app)
        return
    w = Main()
    for a in sys.argv[1:]:
        if a.lower().endswith('.ndir') and os.path.isfile(a):      # 저장해 둔 상태 파일로 시작
            w.load_state(a)
        elif os.path.isdir(a):
            w.active.view.go(a)
    w.show()
    sys.exit(app.exec())


if __name__ == '__main__':
    main()
