"""Exercise a disposable CI host or a separately built loopback-only binary."""

import argparse
import hashlib
import ipaddress
import os
from pathlib import Path
import platform
import ssl
import subprocess
import tempfile
from urllib.parse import parse_qs, urlsplit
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


def run(server, home, loopback):
    lines = server.stdout
    if not next(lines).startswith("Verify "):
        raise RuntimeError("Host startup output was unexpected")
    fingerprint = next(lines).strip().replace(":", "").lower()
    url = next(lines).split()[1]
    code = next(lines).split()[-1]
    address = urlsplit(url)
    ip = ipaddress.ip_address(address.hostname)
    assert address.scheme == "https" and ip.is_private and ip.is_loopback == loopback
    assert (home / ".home-file-transfer" / "code").read_text() == code
    pem = ssl.get_server_certificate((address.hostname, address.port), timeout=5)
    assert hashlib.sha256(ssl.PEM_cert_to_DER_cert(pem)).hexdigest() == fingerprint

    with sync_playwright() as p:
        browser = p.chromium.launch(args=["--no-proxy-server"])
        page = browser.new_page(ignore_https_errors=True)
        page.goto(url, wait_until="networkidle")
        page.fill("form input", code)
        page.click("form button")
        page.wait_for_selector("main")
        check_resume(page, home)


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
    with subprocess.Popen(
        [args.binary], env={**os.environ, "HOME": home}, stdout=subprocess.PIPE, text=True
    ) as server:
        try:
            run(server, Path(home), args.loopback)
        finally:
            server.terminate()
