#!/usr/bin/env python3
"""Maintainer tool for signed dictionary updates (not shipped to end users).

  python scripts/publish_update.py keygen  --out-dir keys/          # once; keep the private key SECRET
  python scripts/publish_update.py build   --key keys/update_private.b64 --out-dir site/ \
        --lang en-US=Dictionaries/Languages/en-US.acpack --revision 2

`build` copies each pack to <out-dir>/<code>-r<revision>.acpack, writes manifest.json (SHA-256, sizes,
licence read from the pack metadata) and manifest.json.sig (base64 Ed25519 signature over the EXACT
manifest bytes). Publish the out-dir over HTTPS (e.g. GitHub Pages / Releases). Users configure
    AutoCorrect update-config --url https://.../manifest.json --key <contents of update_public.b64>
Key/signature formats: raw 32-byte public key and raw 64-byte signature, both base64 (standard alphabet).
Pack metadata is read via the same ACPK1 layout the app uses (see build_dictpacks.py).
"""
import argparse, base64, hashlib, json, sys, zlib
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives import serialization

sys.path.insert(0, str(Path(__file__).parent))


def b64(b: bytes) -> str:
    return base64.b64encode(b).decode()


def keygen(out_dir: Path):
    out_dir.mkdir(parents=True, exist_ok=True)
    sk = Ed25519PrivateKey.generate()
    raw_priv = sk.private_bytes(serialization.Encoding.Raw, serialization.PrivateFormat.Raw, serialization.NoEncryption())
    raw_pub = sk.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    (out_dir / "update_private.b64").write_text(b64(raw_priv) + "\n")
    (out_dir / "update_public.b64").write_text(b64(raw_pub) + "\n")
    print(f"public key (give this to users): {b64(raw_pub)}\nPRIVATE key written to {out_dir/'update_private.b64'} - never commit or share it.")


def pack_metadata(path: Path) -> dict:
    """Reads the pack's metadata (40-byte ACPK1 header, then zlib-compressed JSON)."""
    import struct
    with path.open("rb") as f:
        header = f.read(40)
        magic, _ver, _codec, _flags, _lang, meta_len, _shards, hdr_crc = struct.unpack("<8sHBB16sIII", header)
        if not magic.startswith(b"ACPK1") or (zlib.crc32(header[:36]) & 0xFFFFFFFF) != hdr_crc:
            raise SystemExit(f"{path} is not a valid ACPK1 pack")
        return json.loads(zlib.decompress(f.read(meta_len)).decode("utf-8"))


def pack_license(path: Path) -> str:
    return pack_metadata(path)["license"]


def build(key_file: Path, out_dir: Path, langs, revision: int, community: set, removed: dict):
    sk = Ed25519PrivateKey.from_private_bytes(base64.b64decode(key_file.read_text().strip()))
    out_dir.mkdir(parents=True, exist_ok=True)
    entries = []
    for spec in langs:
        code, _, src = spec.partition("=")
        src = Path(src)
        meta = pack_metadata(src)
        if meta["language_code"] != code:
            raise SystemExit(f"{src} is a '{meta['language_code']}' pack, not '{code}'")
        blob = src.read_bytes()
        name = f"{code}-r{revision}.acpack"
        (out_dir / name).write_bytes(blob)
        entries.append({
            "code": code, "revision": revision, "pack_url": name,
            "sha256": hashlib.sha256(blob).hexdigest(), "size_bytes": len(blob),
            "license": meta["license"], "sources": [],
            "removed_words": removed.get(code, []),
            "optional_community": code in community,
        })
    manifest = json.dumps({"format": 1, "generated_at": __import__("datetime").datetime.now(__import__("datetime").timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                           "languages": entries}, indent=1).encode()
    (out_dir / "manifest.json").write_bytes(manifest)
    (out_dir / "manifest.json.sig").write_text(b64(sk.sign(manifest)) + "\n")
    print(f"wrote {out_dir}/manifest.json (+ .sig) and {len(entries)} pack(s); publish over HTTPS")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    k = sub.add_parser("keygen"); k.add_argument("--out-dir", type=Path, required=True)
    b = sub.add_parser("build")
    b.add_argument("--key", type=Path, required=True); b.add_argument("--out-dir", type=Path, required=True)
    b.add_argument("--lang", action="append", required=True, help="code=path/to/pack.acpack (repeatable)")
    b.add_argument("--revision", type=int, required=True)
    b.add_argument("--community", action="append", default=[], help="mark this language code as an optional community pack")
    b.add_argument("--remove-word", action="append", default=[], help="code:word to retire (explicit removal)")
    a = ap.parse_args()
    if a.cmd == "keygen":
        keygen(a.out_dir)
    else:
        rm = {}
        for r in a.remove_word:
            c, _, w = r.partition(":"); rm.setdefault(c, []).append(w)
        build(a.key, a.out_dir, a.lang, a.revision, set(a.community), rm)
