"""Smoke test for the Windows management UI and its local-only commands."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from urllib.error import HTTPError
from urllib.request import Request, urlopen

def test(binary, temp):
    media = temp / "videos"
    media.mkdir()
    audio = temp / "chapter.mp3"
    audio.write_bytes(b"audio")
    image = temp / "cover.bmp"
    image.write_bytes(b"BM" + struct.pack("<IHHI", 58,0,0,54) + struct.pack("<IIIHHIIIIII",40,1,1,1,24,0,4,0,0,0,0) + bytes([0,0,255,0]))
    (temp/"requests.json").write_text(json.dumps({"items":{
        "123":{"id":123,"type":"movie","title":"Movie request","by":[]},
        "tv456":{"id":456,"type":"tv","title":"Series request","by":[]}}}))
    proc = subprocess.Popen([binary, str(media), "0"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf8", env={**os.environ, "LUMEN_DATA":str(temp), "LUMEN_DISCOVERY_PORT":"0", "LUMEN_MANAGED":"1", "LUMEN_DESKTOP":"1","TMDB_KEY":""})
    try:
        for line in proc.stdout:
            if line.startswith('{'):
                event=json.loads(line)
                if event.get("event")=="console": url=event["value"]
                if event.get("event")=="ready": port=event["value"]; break
        base,token=url.split("/#")
        def call(op,args=None,origin=base,auth=token,raw=False):
            req=Request(base+"/command",json.dumps({"op":op,"args":args or {}}).encode(),{"Authorization":"Bearer "+auth,"Origin":origin,"Content-Type":"application/json"})
            with urlopen(req,timeout=20) as r: return r.read() if raw else json.load(r)
        for origin,auth in [(base,"invalid"),("http://example.invalid",token)]:
            try: call("snapshot",origin=origin,auth=auth)
            except HTTPError as e: assert e.code==403
            else: raise AssertionError("Unauthenticated administration")
        try: urlopen("http://127.0.0.1:%d/command"%port)
        except HTTPError as e: assert e.code in [401,404]
        else: raise AssertionError("Unexpected LAN route")
        call("importBook",{"path":str(audio)})
        book=call("snapshot")["books"][0]
        call("bookTracks",{"id":book["id"],"revision":book["revision"],"tracks":[{"path":str(audio),"title":"First"},{**book["tracks"][0],"title":"Last"}]})
        edited=call("snapshot")["books"][0]
        assert [t["title"] for t in edited["tracks"]]==["First","Last"]
        try: call("bookTracks",{"id":book["id"],"revision":book["revision"],"tracks":book["tracks"]})
        except HTTPError as e: assert e.code==409
        else: raise AssertionError("Stale edit")
        call("bookArt",{"id":book["id"],"kind":"poster","path":str(image)})
        call("removeCover",{"id":book["id"],"kind":"poster"})
        opts={"path":str(image),"name":"red","pack":"Test","zoom":"1","background":"oscuro"}
        assert call("avatarPreview",opts,raw=True).startswith(b"\xff\xd8")
        call("avatar",opts)
        assert any(a["id"]=="Test|red" for a in call("snapshot")["avatars"])
        assert call("preview",{"id":"Test|red","kind":"avatar"},raw=True).startswith(b"\xff\xd8")
        call("deleteBook",{"id":book["id"]})
        assert not call("snapshot")["books"]
        src=temp/"input.mp4"
        src.write_bytes(b"local video fixture")
        call("fulfill",{"tmdbId":123,"path":str(src),"move":False})
        assert src.is_file() and (media/"Movie request.mp4").read_bytes()==src.read_bytes()
        ep=temp/"episode.mp4"
        ep.write_bytes(src.read_bytes())
        call("fulfill",{"tmdbId":456,"move":True,"episodes":[{"path":str(ep),"season":2,"episode":3}]})
        assert not ep.exists() and len(list(media.rglob("*S02E03.mp4")))==1
        call("deleteRequest",{"type":"tv","tmdbId":456})
        assert not any(x["id"]==456 for x in call("snapshot")["requests"])
        # Añadir capítulos a una serie que ya está en la biblioteca: sin petición, desde su ficha.
        show=next(x for x in call("snapshot")["items"] if x["isShow"])
        more=temp/"episode2.mp4"
        more.write_bytes(b"another local video fixture")
        call("fulfill",{"id":show["id"],"move":False,"episodes":[{"path":str(more),"season":2,"episode":4},{"path":str(more),"season":3,"episode":1},{"path":str(more),"season":2,"episode":3}]})
        assert more.is_file()
        assert len(list(media.rglob("*S02E04.mp4")))==1 and len(list(media.rglob("*S03E01.mp4")))==1 and len(list(media.rglob("*S02E03.mp4")))==1
        shown=call("snapshot")["episodes"][show["id"]]
        assert {(e["season"],e["episode"]) for e in shown}=={(2,3),(2,4),(3,1)}
        assert next(media.rglob("*S02E03.mp4")).parent.parent==next(media.rglob("*S03E01.mp4")).parent.parent
        try: call("fulfill",{"id":show["id"],"move":False,"episodes":[{"path":str(more),"season":2,"episode":4}]})
        except HTTPError as e: assert e.code==409
        else: raise AssertionError("Existing episode copied again")
        try: call("fulfill",{"id":"no-such-show","move":False,"episodes":[{"path":str(more),"season":1,"episode":1}]})
        except HTTPError as e: assert e.code==404
        else: raise AssertionError("Unknown series accepted")
        assert call("createPack",{"pack":"Empty pack"})=="Empty pack"
        assert "Empty pack" in call("packs")
        new_book={"title":"New book","author":"Author","poster":str(image),"tracks":[{"path":str(audio),"title":"A"},{"path":str(audio),"title":"B"}]}
        created=call("saveBook",new_book)
        assert created["revision"]==1 and len(created["tracks"])==2 and created["poster"]
        broken={**new_book,"id":created["id"],"revision":1,"tracks":[created["tracks"][0],{"path":str(temp/"missing.mp3"),"title":"Missing"}]}
        try: call("saveBook",broken)
        except HTTPError: pass
        else: raise AssertionError("Missing file accepted")
        assert call("snapshot")["books"][0]==created
        changed=call("saveBook",{"id":created["id"],"revision":1,"title":"Edited","tracks":[created["tracks"][1]],"poster":None})
        assert changed["revision"]==2 and not (temp/"audiobooks"/created["id"]/created["tracks"][0]["id"]).exists()
        print("OK: local permissions, audiobook tracks, covers, avatar pack, preview and deletion")
    finally:
        proc.stdin.close()
        proc.wait(timeout=10)
if __name__=="__main__":
    with tempfile.TemporaryDirectory() as folder: test(str(Path(sys.argv[1]).resolve()),Path(folder))
