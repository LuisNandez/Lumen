"""Exercise the actual Win32 controls with isolated Lumen data."""
import ctypes as C
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

u = C.windll.user32
handle = C.c_void_p
u.FindWindowW.restype = handle
u.FindWindowExW.argtypes = [handle,handle,C.c_wchar_p,C.c_wchar_p]
u.FindWindowExW.restype = handle
u.GetDlgItem.argtypes = [handle,C.c_int]
u.GetDlgItem.restype = handle
u.SendMessageW.argtypes = [handle,C.c_uint,C.c_size_t,handle]
def wait(f):
    for _ in range(130):
        v=f()
        if v:return v
        time.sleep(.1)
    raise RuntimeError("Timeout at line "+str(f.__code__.co_firstlineno))
def text(edit):
    value=C.create_unicode_buffer(1024)
    u.SendMessageW(edit,13,1024,C.cast(value,handle))
    return value.value
def click(w,control): u.SendMessageW(w,273,control,None)
def test(binary,root):
    library=root/"videos"
    library.mkdir()
    (library/"Film.mp4").write_bytes(b"fixture")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    (root/"panel-rust.json").write_text(json.dumps({"root":str(library),"port":port,"open":False}))
    p=subprocess.Popen([binary],env={**os.environ,"LUMEN_DATA":str(root),"LUMEN_DISCOVERY_PORT":"0","TMDB_KEY":""},creationflags=subprocess.CREATE_NO_WINDOW)
    def window():
        w=u.FindWindowW("LumenRustAdmin",None)
        pid=C.c_ulong()
        u.GetWindowThreadProcessId(handle(w),C.byref(pid))
        return w if pid.value==p.pid else None
    try:
        main=wait(window)
        desk=wait(lambda:u.FindWindowExW(main,None,"LumenNativeManagement",None))
        ctl=lambda i:u.GetDlgItem(desk,i)
        wait(lambda:text(ctl(301))=="Film")
        u.SendMessageW(ctl(301),12,0,C.cast(C.c_wchar_p("Nuevo título"),handle))
        click(desk,43)
        wait(lambda:(root/"profiles.json").exists() and "Nuevo título" in (root/"profiles.json").read_text(encoding="utf8"))
        time.sleep(.5)
        for index in range(7):
            click(desk,100+index)
            assert u.SendMessageW(ctl(42),0x146,0,None)>0
        click(desk,111)
        assert not u.IsWindowVisible(handle(desk))
        click(main,1101)
        assert u.IsWindowVisible(handle(desk))
        print("OK: embedded native window, metadata editing, seven sections and settings navigation")
    finally:
        if window():click(window(),1502)
        p.wait(timeout=10)
if __name__=="__main__":
    with tempfile.TemporaryDirectory() as d:test(str(Path(sys.argv[1]).resolve()),Path(d))
