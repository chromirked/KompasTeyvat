"""Build a signed Windows release from the isolated distribution build."""
import ctypes as ct
import hashlib
import os
from pathlib import Path
import sys
import tomllib
import zipfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

ROOT = Path(__file__).resolve().parents[1]
KEY = Path(os.environ["LOCALAPPDATA"]) / "KompasTeyvatPublisher" / "signing.dpapi"
PUBLIC = ROOT / "assets/update.pub"
VERSION = tomllib.loads((ROOT / "rust/Cargo.toml").read_text("utf8"))["workspace"]["package"]["version"]


class Blob(ct.Structure):
    _fields_ = [("length", ct.c_uint32), ("data", ct.c_void_p)]


def dpapi(data, protect):
    buf = ct.create_string_buffer(data)
    src = Blob(len(data), ct.addressof(buf))
    dst = Blob()
    lib = ct.windll.crypt32
    call = lib.CryptProtectData if protect else lib.CryptUnprotectData
    if not call(ct.byref(src), None, None, None, None, 1, ct.byref(dst)):
        raise ct.WinError()
    try:
        return ct.string_at(dst.data, dst.length)
    finally:
        ct.windll.kernel32.LocalFree(ct.c_void_p(dst.data))


def initialize():
    if KEY.exists() or PUBLIC.exists():
        raise SystemExit("Refusing to replace an existing signing key.")
    KEY.parent.mkdir(parents=True, exist_ok=True)
    k = Ed25519PrivateKey.generate()
    with KEY.open("xb") as f:
        f.write(dpapi(k.private_bytes_raw(), True))
    with PUBLIC.open("xb") as f:
        f.write(k.public_key().public_bytes_raw())


def package():
    key = Ed25519PrivateKey.from_private_bytes(dpapi(KEY.read_bytes(), False))
    if key.public_key().public_bytes_raw() != PUBLIC.read_bytes():
        raise SystemExit("Wrong publisher key.")
    exe = ROOT / "rust/target/distribution/release/KompasTeyvat.exe"
    dll = exe.with_name("WebView2Loader.dll")
    files = [exe, dll, ROOT / "LICENSE", ROOT / "THIRD_PARTY_NOTICES.md",
             ROOT / "README.md", ROOT / "README-ID.md"]
    for file in files:
        data = file.read_bytes().lower()
        for local in (str(Path.home()), str(ROOT)):
            for value in (local, local.replace("\\", "/")):
                for encoding in ("utf8", "utf-16le"):
                    if value.lower().encode(encoding) in data:
                        raise SystemExit(f"Local path in {file.name}")
    if PUBLIC.read_bytes() not in exe.read_bytes():
        raise SystemExit("Release is missing the matching updater key.")
    out = ROOT / "dist" / f"v{VERSION}"
    out.mkdir(parents=True, exist_ok=True)
    bundle = out / "KompasTeyvat-Windows-x64.zip"
    with zipfile.ZipFile(bundle, "w", zipfile.ZIP_DEFLATED) as z:
        for file in files:
            if file.name in ("README.md", "README-ID.md"):
                # The portable ZIP does not contain the Rust source tree.
                source = f"https://github.com/chromirked/KompasTeyvat/blob/v{VERSION}/rust/"
                z.writestr(file.name, file.read_text("utf8").replace("](rust/", f"]({source}"))
            else:
                z.write(file, file.name)
        z.write(ROOT / "docs/demo.gif", "docs/demo.gif")
        for language in ("en", "id"):
            badge = f"docs/lang-{language}.svg"
            z.write(ROOT / badge, badge)
    body = bundle.read_bytes()
    sig = key.sign(f"KompasTeyvat/v{VERSION}\n".encode() + body)
    bundle.with_suffix(".zip.sig").write_bytes(sig)
    bundle.with_suffix(".zip.sha256").write_text(hashlib.sha256(body).hexdigest() + "  " + bundle.name + "\n", "ascii")
    print(bundle)


if __name__ == "__main__":
    if sys.argv[1:] == ["--init"]:
        initialize()
    elif not sys.argv[1:]:
        package()
    else:
        raise SystemExit("Usage: python tools/package_release.py [--init]")
