"""Exercise a disposable CI host or a separately built loopback-only binary."""

import argparse
import base64
import hashlib
import ipaddress
import os
from pathlib import Path
import platform
import ssl
import subprocess
import tempfile
from urllib.parse import parse_qs, urlencode, urlsplit
from zipfile import ZipFile

from playwright.sync_api import sync_playwright


def check_resume(page, home):
    folder = home / "Sample"
    (folder / "nested").mkdir(parents=True)
    (folder / "nested" / "你好.bin").write_bytes(bytes(range(256)) * 16385)
    (folder / "empty.txt").touch()
    offsets = []

    def interrupt(route):
        if route.request.method == "POST":
            query = parse_qs(urlsplit(route.request.url).query)
            offsets.append(int(query["offset"][0]))
            if len(offsets) == 2:
                return route.abort()
        route.continue_()

    page.route("**/api/transfer?*", interrupt)
    page.set_input_files("#folder", folder)
    page.wait_for_selector("#resume")
    assert offsets == [0, 4 << 20], offsets
    page.reload()
    page.wait_for_selector("main")
    assert page.locator("article").count() == 0

    page.set_input_files("#folder", folder)
    with page.expect_download() as download:
        page.click("a[download]")
    assert offsets == [0, 4 << 20, 4 << 20], offsets
    with ZipFile(download.value.path()) as archive:
        expected = [f for f in folder.rglob("*") if f.is_file()]
        assert len(archive.namelist()) == len(expected)
        for file in expected:
            assert archive.read(file.relative_to(home).as_posix()) == file.read_bytes()


def check_inbox(page, url):
    requests = []
    page.on("request", lambda req: requests.append(req.url))
    data = page.evaluate("document.createElement('canvas').toDataURL()")
    png = base64.b64decode(data.split(",")[1])

    def share(body, suffix=""):
        response = page.request.post(url + "/api" + suffix, data=body, headers={"X-Share": "1"})
        assert response.status == 201

    for i in range(25):
        share(f"<b>Note {i}</b>")
    share(b"<svg/>", "?name=broken.png")
    for name in ["A.png", "B.png"]:
        share(png, "?name=" + name)
    page.reload()
    page.wait_for_selector("article img")
    assert page.locator("article").count() == 24
    assert "Sample tablet" in page.locator("article .data small").first.inner_text()
    assert page.locator("article.fresh").count() == 24
    page.click("#next-page")
    assert page.locator("article").count() == 5
    page.click("#prev-page")
    page.click('[data-kind="images"]')
    page.select_option("#sort", "name")
    assert page.locator("article").count() == 3
    page.click('[aria-label="Preview A.png"]')
    page.wait_for_selector("#preview img")
    assert "300 × 150 px" in page.inner_text("#preview-meta")
    page.click("#fullscreen")
    page.wait_for_selector("#preview.expanded")
    page.keyboard.press("ArrowRight")
    page.wait_for_selector("#preview img")
    assert page.inner_text("#preview-title") == "B.png"
    page.click("#fullscreen")
    assert not any("/api/item?" in u for u in requests)
    with page.expect_download() as download:
        page.click("#preview-download")
    assert download.value.path().read_bytes() == png
    page.keyboard.press("ArrowRight")
    page.wait_for_selector("#preview-message:text('Preview unavailable')")
    page.keyboard.press("Escape")
    page.click('[data-kind="text"]')
    page.fill('[type="search"]', "Note 24")
    page.click("article .cover")
    assert page.inner_text("#preview pre") == "<b>Note 24</b>"
    page.keyboard.press("Escape")
    page.fill('[type="search"]', "nonexistent")
    page.click("#clear")
    for width in (320, 390, 768, 1024, 1440):
        page.set_viewport_size({"width": width, "height": 800})
        for mode in ("list", "grid"):
            page.click(f"#{mode}-view")
            assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (width, mode)

    # A short window must still expose the bottom of the sticky panel.
    page.set_viewport_size({"width": 1200, "height": 540})
    page.evaluate("window.scrollTo(0, 660)")
    panel = page.locator("#composer")
    assert panel.bounding_box()["y"] == 16
    page.locator("#send").scroll_into_view_if_needed()
    assert page.locator("#send").bounding_box()["y"] < 530
    first = page.locator("article").first.get_attribute("data-id")
    share(png, "?name=A.png")
    page.wait_for_selector("#arrived")
    assert page.locator("article").first.get_attribute("data-id") == first
    page.click("#arrived")
    assert page.locator("article").first.locator("strong").inner_text() == "A.png"
    page.click("#select-files")
    page.locator('.pick[title="Select A.png"]').first.check()
    page.click("#next-page")
    page.locator(".pick").first.check()
    page.click("#prev-page")
    assert page.locator(".pick:checked").count() == 1
    page.locator('.pick[title="Select A.png"]').last.check()
    with page.expect_download(timeout=6000) as archive:
        page.click("#download-zip")
    with ZipFile(archive.value.path()) as files:
        assert len(files.namelist()) == 3
        assert files.read("A.png") == files.read("2-A.png") == png

    page.fill("textarea", "keep my draft")
    paste = """async data=>{
        const clip=new DataTransfer()
        clip.items.add(new File([Uint8Array.from(atob(data.split(',')[1]),c=>c.charCodeAt(0))],'image.png',{type:'image/png'}))
        document.querySelector('textarea').dispatchEvent(new ClipboardEvent('paste',{clipboardData:clip,bubbles:true}))
    }"""
    page.evaluate(paste, data)
    page.click("#cancel-shot")
    assert page.input_value("textarea") == "keep my draft"
    assert page.locator("#count").inner_text() == "30"
    page.evaluate(paste, data)
    page.click("#send-shot")
    page.wait_for_selector('article strong:text("Screenshot")')
    assert page.input_value("textarea") == "keep my draft"
    with page.expect_download() as original:
        page.locator('article:has(strong:text("Screenshot")) a').click()
    assert original.value.path().read_bytes() == png
    assert not page.locator("article.fresh strong:text('Screenshot')").count()
    page.click("#send")
    page.wait_for_selector("article strong:text('keep my draft')")
    assert not page.input_value("textarea")
    page.set_viewport_size({"width": 390, "height": 800})
    page.evaluate("window.scrollTo(0, 900)")
    assert panel.bounding_box()["y"] < 0
    return png


def check_camera(phone, receiver, png):
    phone.set_viewport_size({"width": 390, "height": 800})
    phone.fill("textarea", "camera draft")
    photo = {"name": "Camera.png", "mimeType": "image/png", "buffer": png}
    with phone.expect_file_chooser() as chooser:
        phone.click("#take-photo")
    assert chooser.value.element.get_attribute("capture") == "environment"
    chooser.value.set_files(photo)
    phone.locator("#screenshot img").evaluate("img => img.decode()")
    phone.click("#cancel-shot")
    assert phone.input_value("textarea") == "camera draft"
    assert not phone.locator("article:has-text('Camera.png')").count()

    phone.set_input_files("#camera", photo)
    phone.click("#send-shot")
    phone.wait_for_selector("article:has-text('Camera.png')")
    assert phone.input_value("textarea") == "camera draft"
    assert not phone.locator("article.fresh:has-text('Camera.png')").count()
    receiver.bring_to_front()
    receiver.click("#arrived")
    with receiver.expect_download() as original:
        receiver.click("article.fresh:has-text('Camera.png') a[download]")
    assert original.value.path().read_bytes() == png

    receiver.click("#select-files")
    receiver.check('.pick[title="Select Camera.png"]')
    phone.once("dialog", lambda dialog: dialog.accept())
    phone.click('[aria-label="Remove Camera.png"]')
    receiver.wait_for_selector("#selection-size:text('removed')")
    assert receiver.is_disabled("#download-zip")
    receiver.click("#select-files")
    assert "removed" not in receiver.inner_text("#selection-size")


def check_background_arrival(page, sender, url):
    page.bring_to_front()
    page.evaluate("window.scrollTo(0, 0)")
    page.evaluate("Object.defineProperty(document, 'hidden', {value: true, configurable: true})")
    page.evaluate("async () => { while (loading) await new Promise(requestAnimationFrame) }")
    seen = page.evaluate("localStorage.inboxSeen")
    response = sender.request.post(url + "/api", data="While away", headers={"X-Share": "1"})
    assert response.status == 201
    page.evaluate("refresh()")
    page.wait_for_selector("article.fresh:has-text('While away')")
    assert page.evaluate("localStorage.inboxSeen") == seen
    page.evaluate("delete document.hidden; document.dispatchEvent(new Event('visibilitychange'))")
    assert int(page.evaluate("localStorage.inboxSeen")) > int(seen)


def check_trash(page, png):
    # The phone removed this file. Restore it from the other browser.
    row = page.locator("#trash-items li:has-text('Camera.png')")
    page.click("#open-trash")
    row.locator(".restore").click()
    row.wait_for(state="detached")
    page.click("#trash-close")
    page.reload()
    with page.expect_download() as recovered:
        page.click('[aria-label="Download Camera.png"]')
    assert recovered.value.path().read_bytes() == png

    remove = page.locator('[aria-label="Remove Camera.png"]')

    def remove_photo():
        page.once("dialog", lambda dialog: dialog.accept())
        remove.click()
        remove.wait_for(state="detached")

    remove_photo()
    page.click("#undo")
    remove_photo()
    page.click("#open-trash")
    purge = row.locator(".purge")
    with page.expect_event("dialog") as confirmation:
        page.once("dialog", lambda dialog: dialog.dismiss())
        purge.click()
    assert confirmation.value.type == "confirm"
    assert row.is_visible()
    page.once("dialog", lambda dialog: dialog.accept())
    purge.click()
    row.wait_for(state="detached")
    page.click("#trash-close")
    assert not remove.count()


def check_bundle(sender, receiver):
    parts = {"packing.txt": b"Boots", "route.txt": b"Trailhead"}
    def interrupt_second(route):
        query = parse_qs(urlsplit(route.request.url).query)
        if route.request.method == "POST" and query["name"] == ["route.txt"]:
            return route.abort()
        route.continue_()

    sender.route("**/api/transfer?*", interrupt_second)
    sender.set_input_files("#files", [
        {"name": name, "mimeType": "text/plain", "buffer": body}
        for name, body in parts.items()
    ])
    sender.fill("#caption", "Weekend hike")
    sender.click("#send-bundle")
    sender.wait_for_selector("#resume")
    sender.unroute("**/api/transfer?*", interrupt_second)
    sender.click("#resume")
    sender.wait_for_selector(".bundle summary:has-text('Weekend hike')")

    receiver.reload()
    bundle = receiver.locator(".bundle:has-text('Weekend hike')")
    summary = bundle.locator("summary")
    summary.wait_for()
    assert bundle.get_attribute("open") is None
    summary.click()
    bundle.locator("article").nth(1).wait_for()
    assert bundle.locator("article:visible").count() == 2
    with receiver.expect_download() as download:
        bundle.locator(".download-all").click()
    with ZipFile(download.value.path()) as archive:
        assert sorted(archive.namelist()) == sorted(parts)
        for name, body in parts.items():
            assert archive.read(name) == body

    receiver.fill('[type="search"]', "packing.txt")
    receiver.wait_for_selector('[aria-label="Download packing.txt"]')
    assert receiver.locator("article:visible").count() == 1


def check_pins(page, other):
    assert "14 days" in page.inner_text("#cleanup")
    note = page.locator('article:has-text("While away") .pin')
    note.click()
    assert page.locator("#items > article:first-child .pin").get_attribute("aria-pressed") == "true"
    page.reload()
    page.wait_for_selector('#items > article:first-child:has-text("While away") .pin[aria-pressed=true]')
    other.reload()
    other.wait_for_selector('article:has-text("While away") .pin[aria-pressed=false]')
    note.click()
    assert page.locator("#items > .bundle:first-child").is_visible()
    page.click(".bundle summary")
    page.click('[aria-label="Pin packing.txt in this browser"]')
    assert page.locator(".bundle article").first.locator("strong").inner_text() == "packing.txt"
    page.fill('[type="search"]', "packing.txt")
    assert page.locator(".pin").get_attribute("aria-pressed") == "true"
    page.click(".pin")
    assert page.locator(".pin").get_attribute("aria-pressed") == "false"


def check_full_notes(page, url):
    text = "Travel plans " + "Packing list\n" * 80 + " Café in Kampala"
    response = page.request.post(url + "/api", data=text, headers={"X-Share": "1"})
    assert response.status == 201
    page.reload()
    page.wait_for_selector("article:has-text('Travel plans')")
    requests = []
    page.on("request", lambda req: requests.append(req.url))
    search = page.locator('[type="search"]')
    search.fill("CAFÉ IN KAMPALA")
    page.wait_for_selector("article:has-text('Travel plans')")
    assert page.locator("article").count() == 1
    assert "Kampala" not in page.inner_text("#items")
    assert not any("/api/item?" in u for u in requests)
    page.click("article .cover")
    assert page.locator("#preview pre").text_content() == text
    assert page.inner_text("#preview mark") == "Café in Kampala"
    assert page.locator("#preview-stage").evaluate("el => el.scrollTop > 0")
    page.keyboard.press("Escape")
    page.click('[data-kind="files"]')
    page.wait_for_selector("#empty")
    page.click('[data-kind="text"]')
    page.wait_for_selector("article:has-text('Travel plans')")
    page.route("**/api/search", lambda route: route.abort())
    search.fill("While away")
    page.wait_for_selector("#search-status:has-text('unavailable')")
    assert page.locator("article:has-text('While away')").count() == 1


def check_clipboard(sender, receiver):
    sender.reload()
    sender.wait_for_selector("main")
    sender.evaluate("""() => {
        window.reads = 0
        Object.defineProperty(navigator, 'clipboard', {value: {
            readText: async () => { window.reads++; return 'https://example.org/trail' }
        }})
    }""")
    sender.click("#paste")
    assert sender.evaluate("window.reads") == 1
    link = sender.input_value("textarea")
    assert link == "https://example.org/trail"
    sender.select_option("#expiry", "1")
    assert sender.is_visible("#expiry-warning")
    assert not sender.locator("article:has-text('example.org/trail')").count()
    sender.click("#send")
    sender.wait_for_selector("article .expires")
    assert sender.input_value("#expiry") == ""
    receiver.reload()
    receiver.click('[data-kind="text"]')
    receiver.wait_for_selector("#clipboard-history")
    receiver.fill('[type="search"]', "example.org/trail")
    row = receiver.locator("article:has-text('example.org/trail')")
    row.locator(".pin").click()
    assert "Expires" in row.inner_text()
    receiver.evaluate("""Object.defineProperty(navigator, 'clipboard', {value: {
        writeText: async text => {window.copied = text}
    }})""")
    row.locator('[aria-label="Copy text"]').click()
    row.locator('[aria-label="Copied"]').wait_for()
    assert receiver.evaluate("window.copied") == link
    deadline = row.locator(".expires").get_attribute("title")
    receiver.once("dialog", lambda dialog: dialog.accept())
    row.locator(".remove").click()
    row.wait_for(state="detached")
    receiver.click("#undo")
    assert row.locator(".expires").get_attribute("title") == deadline


def check_delivery(sender, receiver, other, url, png):
    headers = {"X-Share": "1"}
    target = receiver.request.get(url + "/api/session").json()["address"]
    sender.reload(wait_until="networkidle")
    sender.select_option("#recipient", target)
    sender.fill("textarea", "Secret " + "x" * 400 + " private needle")
    sender.click("#send")
    sender.wait_for_selector("article .delivery")
    def interrupt(route):
        if route.request.method == "POST":
            assert parse_qs(urlsplit(route.request.url).query)["to"] == [target]
            return route.abort()
        route.continue_()

    sender.route("**/api/transfer?*", interrupt)
    sender.set_input_files("#files", {"name": "personal.png", "mimeType": "image/png", "buffer": png})
    sender.wait_for_selector("#resume")
    sender.unroute("**/api/transfer?*", interrupt)
    sender.select_option("#recipient", "")
    sender.click("#open-history")
    sender.click("#retry-transfer")
    sender.locator("article .delivery").nth(1).wait_for()
    assert sender.input_value("#recipient") == target
    receiver.reload(wait_until="networkidle")
    receiver.wait_for_selector("article .delivery")
    items = [i for i in receiver.request.get(url + "/api").json() if i.get("delivery")]
    assert len(items) == 2 and all(i["delivery"]["received"] is None for i in items)
    assert not any(i.get("delivery") for i in other.request.get(url + "/api").json())
    for item in items:
        suffix = "?" + urlencode({"id": item["id"]})
        assert receiver.request.get(url + "/api/item" + suffix).ok
        assert other.request.get(url + "/api/item" + suffix).status == 404
        assert receiver.request.get(url + "/api/preview" + suffix).status == 415
        assert other.request.get(url + "/api/preview" + suffix).status == 404
        assert other.request.delete(url + "/api/item" + suffix, headers=headers).status == 404
        assert sender.request.post(url + "/api/confirm" + suffix, headers=headers).status == 404
        if item["preview"] is None:
            assert receiver.request.get(url + "/api/image" + suffix).ok
            assert other.request.get(url + "/api/image" + suffix).status == 404
    for page, count in [(receiver, 1), (other, 0)]:
        hits = page.request.post(url + "/api/search", data="private needle", headers=headers)
        assert len(hits.json()) == count
    receiver.click("#open-history")
    receiver.locator("#transfers button").first.click()
    receiver.wait_for_selector("#transfers span:text('Receipt confirmed')")
    sender.click("#open-history")
    sender.wait_for_selector("#transfers span:text('Receipt confirmed')")
    removed = receiver.request.delete(url + "/api/item" + suffix, headers=headers).json()
    key = removed["key"]
    assert all(i["key"] != key for i in other.request.get(url + "/api/trash").json()["items"])
    restore = url + "/api/trash?" + urlencode({"key": key})
    assert other.request.post(restore, headers=headers).status == 404
    assert other.request.delete(restore, headers=headers).status == 404
    assert sender.request.post(restore, headers=headers).ok
    assert other.request.get(url + "/api/item" + suffix).status == 404


def check_media(page, url):
    import io
    import wave

    sound = io.BytesIO()
    with wave.open(sound, "wb") as wav:
        wav.setparams((1, 2, 8000, 0, "NONE", ""))
        wav.writeframes(bytes(80000))
    pdf = page.pdf()
    for name, body in [("test.wav", sound.getvalue()), ("bad.mp4", b"bad"), ("test.pdf", pdf)]:
        assert page.request.post(url + "/api?name=" + name, data=body, headers={"X-Share": "1"}).ok
    page.reload(wait_until="networkidle")
    page.click('[aria-label="Preview test.wav"]')
    audio = page.wait_for_selector("#preview audio")
    assert audio.evaluate("a => a.paused && a.controls && a.preload==='none'")
    audio.evaluate("a => a.play()")
    assert not audio.evaluate("a => a.paused")
    response = page.request.get(url + audio.get_attribute("src"), headers={"Range": "bytes=0-3"})
    assert response.status == 206 and response.body() == b"RIFF"
    page.click("#preview-close")
    page.wait_for_selector("#preview audio", state="detached")
    assert audio.evaluate("a => a.paused && !a.hasAttribute('src')")
    page.click('[aria-label="Preview bad.mp4"]')
    page.eval_on_selector("#preview video", "v => v.play().catch(()=>{})")
    page.wait_for_selector("#preview-message:text('Playback unavailable')")
    page.click("#preview-close")
    page.click('[aria-label="Preview test.pdf"]')
    with page.expect_download() as download:
        page.click("#preview-download")
    assert download.value.path().read_bytes() == pdf
    if page.evaluate("navigator.pdfViewerEnabled"):
        frame = page.wait_for_selector("#preview iframe")
        response = page.request.get(url + frame.get_attribute("src"))
        assert response.headers["content-type"] == "application/pdf"
        assert "default-src 'none'" in response.headers["content-security-policy"]
        assert response.body() == pdf


def check_sharing(page, receiver, other, url, code):
    manifest = page.request.get(url + "/app.webmanifest").json()
    for icon in manifest["icons"]:
        assert page.request.get(url + icon["src"]).body().startswith(b"\x89PNG")
    page.keyboard.press("/")
    assert page.locator("[type=search]").evaluate("el => el === document.activeElement")
    page.keyboard.press("n")
    assert page.input_value("[type=search]") == "n"
    page.fill("[type=search]", "")
    page.locator("[type=search]").blur()
    page.keyboard.press("n")
    assert page.locator("textarea").evaluate("el => el === document.activeElement")
    page.emulate_media(color_scheme="dark")
    assert page.evaluate("getComputedStyle(document.documentElement).colorScheme") == "dark"
    assert page.evaluate("() => navigator.serviceWorker.getRegistration().then(r => !!r)")
    page.add_init_script("""Object.defineProperty(window, 'launchQueue', {
        value:{setConsumer:callback=>window.openFiles=callback}
    })""")
    page.reload(wait_until="networkidle")
    page.fill("textarea", "Existing draft")
    page.evaluate("""openFiles({files:[{getFile:()=>new File(['local'], 'from-desktop.txt')}]})""")
    page.wait_for_selector("#incoming li:text('from-desktop.txt')")
    assert urlsplit(url).netloc in page.inner_text("#incoming-host")
    page.click("#cancel-incoming")
    assert page.input_value("textarea") == "Existing draft"
    assert not any(item["id"].endswith("from-desktop.txt") for item in page.request.get(url+"/api").json())

    page.context.clear_cookies()
    with page.expect_navigation():
        page.evaluate("""() => {
            const form=document.createElement('form')
            form.action='/share'
            form.method='post'
            form.enctype='multipart/form-data'
            form.innerHTML='<input name="text" value="Private share test"><input type="file" name="files">'
            const transfer=new DataTransfer()
            transfer.items.add(new File(['mobile'], 'from-mobile.txt'))
            form.elements.files.files=transfer.files
            document.body.append(form)
            form.submit()
        }""")
    page.fill("[aria-label='Access code']", code)
    page.click("form button")
    page.wait_for_selector("#incoming li:text('from-mobile.txt')")
    assert page.inner_text("#incoming pre") == "Private share test"
    target = receiver.request.get(url + "/api/session").json()["address"]
    page.select_option("#incoming select", target)
    page.click("#send-incoming")
    page.wait_for_selector("#active-transfer[hidden]", state="attached")
    def shared(client):
        return [i for i in client.request.get(url + "/api").json()
                if i["id"].endswith("from-mobile.txt") or i["preview"] == "Private share test"]
    assert len(shared(receiver)) == 2
    assert not shared(other)


def run(server, home, loopback):
    lines = server.stdout
    assert next(lines).startswith("Cleanup enabled.")
    if not next(lines).startswith("Verify "):
        raise RuntimeError("Host startup output was unexpected")
    fingerprint = next(lines).strip().replace(":", "").lower()
    url = next(lines).split()[1]
    assert next(lines).strip() == "Access code stored in ~/.home-file-transfer/code"
    code = (home / ".home-file-transfer" / "code").read_text()
    address = urlsplit(url)
    ip = ipaddress.ip_address(address.hostname)
    assert address.scheme == "https" and ip.is_private and ip.is_loopback == loopback
    assert len(code) == 10
    pem = ssl.get_server_certificate((address.hostname, address.port), timeout=5)
    assert hashlib.sha256(ssl.PEM_cert_to_DER_cert(pem)).hexdigest() == fingerprint

    # Service workers need a trusted host even in a context with ignore_https_errors.
    public_key = subprocess.check_output(["openssl", "x509", "-pubkey", "-noout"], input=pem.encode())
    der = subprocess.check_output(["openssl", "pkey", "-pubin", "-outform", "DER"], input=public_key)
    pin = base64.b64encode(hashlib.sha256(der).digest()).decode()
    with sync_playwright() as p:
        browser = p.chromium.launch(args=["--no-proxy-server", "--ignore-certificate-errors-spki-list=" + pin])

        def connect():
            page = browser.new_page(ignore_https_errors=True)
            page.goto(url, wait_until="networkidle")
            page.fill("[aria-label='Access code']", code)
            page.fill("#device-name", "Sample tablet")
            page.click("form button")
            page.wait_for_selector("main")
            return page

        invite = browser.new_page(ignore_https_errors=True)
        invite.goto(url + "/#pair=invalid", wait_until="networkidle")
        assert invite.is_visible("text=Join verified host")
        assert "SHA-256" in invite.inner_text("form")
        assert "#" not in invite.url
        invite.close()
        sw = browser.new_page(ignore_https_errors=True, locale="sw-KE")
        sw.goto(url, wait_until="networkidle")
        assert sw.locator("html").get_attribute("lang") == "sw"
        sw.fill("[aria-label='Msimbo wa kuingia']", code)
        sw.click("form button:text('Unganisha')")
        sw.wait_for_selector("#state:text('Imeunganishwa')")
        assert sw.inner_text("#choose-files") == "Chagua faili"
        sw.wait_for_selector("#empty h3:text('Kikasha chako ni tupu')")
        for width in (320, 390, 1280):
            sw.set_viewport_size({"width": width, "height": 800})
            assert sw.evaluate("document.documentElement.scrollWidth <= innerWidth"), width
        sw.evaluate("receiveShare({files:[],text:'Download'})")
        assert sw.inner_text("#incoming pre") == "Download"
        sw.click("#cancel-incoming:text('Ghairi')")
        sw.close()
        page = connect()
        check_resume(page, home)
        png = check_inbox(page, url)
        phone = connect()
        check_camera(phone, page, png)
        check_background_arrival(page, phone, url)
        check_trash(page, png)
        check_bundle(page, phone)
        check_pins(page, phone)
        check_clipboard(phone, page)
        check_full_notes(page, url)
        check_delivery(page, phone, connect(), url, png)
        check_media(connect(), url)
        check_sharing(connect(), phone, page, url, code)
        browser.close()


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary")
parser.add_argument("--loopback", action="store_true", help="Require a loopback-only test build")
args = parser.parse_args()
if not __debug__:
    parser.error("Run with Python assertions enabled.")
if not args.loopback and not (
    os.getenv("GITHUB_ACTIONS") == "true"
    and platform.system() == "Linux"
    and platform.freedesktop_os_release()["ID"] == "ubuntu"
):
    parser.error("Use an isolated Ubuntu Actions runner or a loopback-only test build.")
with tempfile.TemporaryDirectory() as home:
    env = {**os.environ, "HOME": home, "HOMEDROP_KEEP_DAYS": "14"}
    env.pop("HOMEDROP_DATA_DIR", None)
    with subprocess.Popen(
        [args.binary], env=env,
        stdout=subprocess.PIPE, text=True
    ) as server:
        try:
            run(server, Path(home), args.loopback)
        finally:
            server.terminate()
