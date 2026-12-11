#!/usr/bin/env python3
"""Build a release and package it for distribution.

    python3 tools/package.py                 # host platform
    python3 tools/package.py --universal     # macOS: arm64 + x86_64 in one app
    python3 tools/package.py --target x86_64-pc-windows-msvc

Output goes to dist/:
  macOS    ZV-Flight-Sim-<ver>-macos-<arch>.zip (+ .dmg) with "ZV Flight Sim.app"
  Windows  zvflightsim-<ver>-windows-<arch>.zip
  Linux    zvflightsim-<ver>-linux-<arch>.tar.gz

Every package carries the project licences, JSBSim's LGPL text and a
THIRD_PARTY.md listing the Rust crates compiled in. macOS bundles are signed
ad hoc unless MACOS_SIGN_IDENTITY names a Developer ID certificate.

Pure standard library; needs cargo (and codesign/hdiutil/lipo on macOS).
"""

import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
BIN = "zvflightsim"
APP_NAME = "ZV Flight Sim"
BUNDLE_ID = "lab.zerovoid.zvflightsim"


def run(cmd, **kw):
    print("+", " ".join(str(c) for c in cmd), flush=True)
    subprocess.run(cmd, check=True, **kw)


def host_target():
    out = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(line.split(": ")[1] for line in out.splitlines() if line.startswith("host: "))


def version():
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout)
    return next(p["version"] for p in meta["packages"] if p["name"] == BIN)


def build(target):
    run(["cargo", "build", "--release", "--locked", "--target", target, "--bin", BIN], cwd=ROOT)
    exe = BIN + (".exe" if "windows" in target else "")
    return ROOT / "target" / target / "release" / exe


def third_party(target, out):
    """Markdown list of every crate compiled for `target`, with licence."""
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", target],
        cwd=ROOT, capture_output=True, text=True, check=True).stdout)
    used = {n["id"] for n in meta["resolve"]["nodes"]}
    rows = sorted(
        (p["name"], p["version"], p.get("license") or "see crate", p.get("repository") or "")
        for p in meta["packages"] if p["id"] in used and p["name"] not in (BIN, "zv-jsbsim"))
    lines = [
        "# Third-party software",
        "",
        "ZV Flight Sim is MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE).",
        "",
        "## JSBSim",
        "",
        "Flight dynamics: JSBSim 1.3.3 (https://github.com/JSBSim-Team/jsbsim),",
        "LGPL-2.1-or-later, statically linked. Its aircraft, engine and systems data",
        "ship in assets/jsbsim. The licence is in licenses/JSBSim-COPYING. The",
        "complete corresponding source, including the exact JSBSim revision and the",
        "build scripts to relink against a modified JSBSim, is at the project's",
        "source repository.",
        "",
        "## Rust crates",
        "",
        "| Crate | Version | Licence | Source |",
        "|---|---|---|---|",
    ]
    lines += [f"| {n} | {v} | {l} | {r} |" for n, v, l, r in rows]
    lines += [
        "",
        "## Runtime data (downloaded, not included)",
        "",
        "- Elevation: Terrain Tiles on AWS Open Data (Mapzen; SRTM and others).",
        "- Imagery: Sentinel-2 cloudless 2016 by EOX IT Services GmbH, CC BY 4.0",
        "  (contains modified Copernicus Sentinel data 2016).",
        "- Airports and runways: OurAirports, public domain.",
        "- Weather: aviationweather.gov (NOAA), public domain.",
        "",
    ]
    out.write_text("\n".join(lines), encoding="utf-8")
    return len(rows)


def copy_common(dest, target):
    """Licences and notices next to the program."""
    dest.mkdir(parents=True, exist_ok=True)
    for f in ("LICENSE-MIT", "LICENSE-APACHE", "README.md"):
        shutil.copy2(ROOT / f, dest / f)
    (dest / "licenses").mkdir(exist_ok=True)
    shutil.copy2(ROOT / "vendor/jsbsim/COPYING", dest / "licenses" / "JSBSim-COPYING")
    n = third_party(target, dest / "THIRD_PARTY.md")
    print(f"  THIRD_PARTY.md: {n} crates")


def copy_assets(dest):
    shutil.copytree(ROOT / "assets", dest, dirs_exist_ok=False,
                    ignore=shutil.ignore_patterns(".DS_Store", "*.blend1"))


def arch_label(target):
    return {"aarch64": "arm64", "x86_64": "x64"}.get(target.split("-")[0], target.split("-")[0])


def package_macos(exe, label, ver, target_for_meta):
    stage = DIST / f"stage-macos-{label}"
    shutil.rmtree(stage, ignore_errors=True)
    app = stage / f"{APP_NAME}.app"
    contents = app / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    shutil.copy2(exe, contents / "MacOS" / BIN)
    copy_assets(contents / "Resources" / "assets")
    copy_common(contents / "Resources", target_for_meta)
    (contents / "Info.plist").write_text(f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>{APP_NAME}</string>
  <key>CFBundleDisplayName</key><string>{APP_NAME}</string>
  <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>
  <key>CFBundleExecutable</key><string>{BIN}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{ver}</string>
  <key>CFBundleVersion</key><string>{ver}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.simulation-games</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>MIT OR Apache-2.0. JSBSim: LGPL-2.1.</string>
</dict>
</plist>
""", encoding="utf-8")
    copy_common(stage, target_for_meta)
    identity = os.environ.get("MACOS_SIGN_IDENTITY", "-")
    sign = ["codesign", "--force", "--deep", "--sign", identity]
    if identity != "-":
        sign += ["--options", "runtime", "--timestamp"]
    run(sign + [str(app)])
    base = f"ZV-Flight-Sim-{ver}-macos-{label}"
    out_zip = DIST / f"{base}.zip"
    out_zip.unlink(missing_ok=True)
    # ditto keeps the bundle's symlinks, permissions and signature intact.
    run(["ditto", "-c", "-k", "--sequesterRsrc", str(stage), str(out_zip)])
    out_dmg = DIST / f"{base}.dmg"
    out_dmg.unlink(missing_ok=True)
    run(["hdiutil", "create", "-quiet", "-volname", APP_NAME, "-srcfolder", str(stage),
         "-ov", "-format", "UDZO", str(out_dmg)])
    return [out_zip, out_dmg]


def package_windows(exe, label, ver, target):
    name = f"zvflightsim-{ver}-windows-{label}"
    stage = DIST / name
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(parents=True)
    shutil.copy2(exe, stage / exe.name)
    copy_assets(stage / "assets")
    copy_common(stage, target)
    out = DIST / f"{name}.zip"
    out.unlink(missing_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(stage.rglob("*")):
            z.write(f, f.relative_to(DIST))
    return [out]


def package_linux(exe, label, ver, target):
    name = f"zvflightsim-{ver}-linux-{label}"
    stage = DIST / name
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(parents=True)
    shutil.copy2(exe, stage / BIN)
    (stage / BIN).chmod(0o755)
    copy_assets(stage / "assets")
    copy_common(stage, target)
    (stage / "zvflightsim.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=ZV Flight Sim\n"
        "Comment=Flight simulator with real-world terrain and weather\n"
        "Exec=zvflightsim\nCategories=Game;Simulation;\nTerminal=false\n", encoding="utf-8")
    out = DIST / f"{name}.tar.gz"
    out.unlink(missing_ok=True)
    with tarfile.open(out, "w:gz") as t:
        t.add(stage, arcname=name)
    return [out]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--target", help="Rust target triple (default: host)")
    ap.add_argument("--universal", action="store_true", help="macOS: build arm64 + x86_64 and merge")
    args = ap.parse_args()

    if not (ROOT / "vendor/jsbsim/CMakeLists.txt").exists():
        sys.exit("vendor/jsbsim is empty: run `git submodule update --init`")
    DIST.mkdir(exist_ok=True)
    ver = version()

    if args.universal:
        if platform.system() != "Darwin":
            sys.exit("--universal is only for macOS")
        targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
        exes = [build(t) for t in targets]
        merged = ROOT / "target" / "universal" / BIN
        merged.parent.mkdir(parents=True, exist_ok=True)
        run(["lipo", "-create", "-output", str(merged)] + [str(e) for e in exes])
        outputs = package_macos(merged, "universal", ver, targets[0])
    else:
        target = args.target or host_target()
        exe = build(target)
        label = arch_label(target)
        if "apple-darwin" in target:
            outputs = package_macos(exe, label, ver, target)
        elif "windows" in target:
            outputs = package_windows(exe, label, ver, target)
        elif "linux" in target:
            outputs = package_linux(exe, label, ver, target)
        else:
            sys.exit(f"unsupported target {target}")

    for o in outputs:
        print(f"{o.relative_to(ROOT)}  {o.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
