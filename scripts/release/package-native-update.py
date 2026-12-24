"""Prepare a signed Sparkle update locally."""
import argparse
import os
from pathlib import Path
import plistlib
import re
import stat
import subprocess
import tempfile
from urllib.parse import urlparse
import xml.etree.ElementTree as ET


def run(*args):
    subprocess.run([str(arg) for arg in args], check=True)


def protected_file(path, parser, label):
    try:
        value = path.lstat()
    except OSError:
        parser.error(f"{label} file is unavailable")
    if not stat.S_ISREG(value.st_mode) or value.st_uid != os.getuid() or stat.S_IMODE(value.st_mode) & 0o077:
        parser.error(f"{label} must be a regular file owned by the current user with owner-only permissions")


def system_version(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", value):
        return None
    parts = tuple(map(int, value.split(".")))
    return parts + (0,) * (3 - len(parts))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--notary-profile", help="Optional existing notarytool Keychain profile")
    parser.add_argument("--ed-key-file", type=Path, help="Owner-only Sparkle Ed25519 seed file; defaults to Sparkle's Keychain key")
    parser.add_argument("--download-url-prefix", required=True, help="HTTPS directory where archives will be published")
    parser.add_argument("--sparkle", type=Path, default=Path("target/sparkle"))
    args = parser.parse_args()
    parsed = urlparse(args.download_url_prefix)
    if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
        parser.error("The download directory must be an HTTPS URL without credentials, query or fragment")
    info = plistlib.loads((args.bundle / "Contents/Info.plist").read_bytes())
    if info.get("VorkspaceDataMode") != "vorkspace-data" or not info.get("SUPublicEDKey") or not info.get("SUFeedURL"):
        parser.error("Bundle must have explicit release update configuration")
    if not re.fullmatch(r"\d+(?:\.\d+){0,2}", info.get("CFBundleVersion", "")):
        parser.error("Bundle build number must contain one to three numeric components")
    if not re.fullmatch(r"\d+\.\d+\.\d+", info.get("CFBundleShortVersionString", "")):
        parser.error("Bundle version must contain three numeric components")
    minimum = system_version(info.get("LSMinimumSystemVersion"))
    if "LSMinimumSystemVersion" in info and minimum is None:
        parser.error("Bundle minimum macOS version must contain one to three numeric components")
    if args.ed_key_file:
        protected_file(args.ed_key_file, parser, "Ed25519 key")
    run("codesign", "--verify", "--deep", "--strict", args.bundle)
    if args.notary_profile:
        # Apple's notarization service accepts Developer ID signatures only.
        run("codesign", "--verify", "-R=anchor apple generic", args.bundle)
    args.output.mkdir(parents=True, exist_ok=True)
    archive = args.output / f"vorkspace-native-{info['CFBundleVersion']}.zip"
    if archive.exists():
        parser.error(f"Refusing to replace existing update: {archive}")
    if args.notary_profile:
        with tempfile.TemporaryDirectory(prefix="native-notarize-") as tmp:
            submission = Path(tmp) / "submission.zip"
            run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", args.bundle, submission)
            run("xcrun", "notarytool", "submit", submission, "--keychain-profile", args.notary_profile, "--wait")
            run("xcrun", "stapler", "staple", args.bundle)
            run("xcrun", "stapler", "validate", args.bundle)
            run("spctl", "--assess", "--type", "execute", args.bundle)
    run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", args.bundle, archive)
    # Sparkle verifies the public key matches the bundle. Pass a protected file
    # path or let Sparkle use Keychain; never expose private key bytes in argv.
    key_args = ("--ed-key-file", args.ed_key_file) if args.ed_key_file else ()
    run(args.sparkle / "bin/generate_appcast", *key_args, "--download-url-prefix", args.download_url_prefix.rstrip("/") + "/", args.output)
    # generate_appcast exits successfully even when a mismatched key causes an
    # unsigned enclosure. Refuse that output rather than announcing an unusable
    # update; the stock verifier checks its archive signature as well.
    sparkle_ns = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
    url = args.download_url_prefix.rstrip("/") + "/" + archive.name
    signatures = []
    for feed in args.output.glob("*.xml"):
        for item in ET.parse(feed).iter("item"):
            enclosure = item.find("enclosure")
            if enclosure is None or enclosure.get("url") != url:
                continue
            if enclosure.get("length") != str(archive.stat().st_size):
                parser.error("Sparkle appcast archive length does not match the packaged update")
            if minimum is not None and system_version(item.findtext(sparkle_ns + "minimumSystemVersion")) != minimum:
                parser.error("Sparkle appcast minimum macOS version does not match the packaged update")
            signatures.append(enclosure.get(sparkle_ns + "edSignature"))
    if not signatures or not all(signatures):
        parser.error("Sparkle did not sign this update; verify the signing key matches the bundle's SUPublicEDKey")
    for signature in set(signatures):
        run(args.sparkle / "bin/sign_update", "--verify", *key_args, archive, signature)
    print(f"Prepared {archive} and its appcast. Nothing was uploaded.")


if __name__ == "__main__":
    main()
