"""Build the portable Windows x64 archive with dependency notices."""
from pathlib import Path
import hashlib
import json
import os
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target/release"
DIRECT = ROOT / "direct/target/release"
OUTPUT = ROOT / "release"


def cargo(*args, capture=False):
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE if capture else None
    ).stdout


def notices(packages):
    sections = [(ROOT / "NOTICES.txt").read_text(encoding="utf-8").rstrip()]
    licenses = {}
    for package in packages:
        if not package["source"] or package["name"] == "vigem-client":
            continue
        path = Path(package["manifest_path"]).parent
        name = f"{package['name']} {package['version']}"
        if "MIT" not in package["license"] and package["license"] != "Zlib":
            raise ValueError(f"Review license for {name}")
        for file in ("LICENSE-MIT", "LICENSE-MIT.md", "LICENSE-MIT0", "LICENSE", "LICENSE.md"):
            if (path / file).is_file():
                text = (path / file).read_text(encoding="utf-8").strip()
                licenses.setdefault(text, []).append(name)
                break
        else:
            raise FileNotFoundError(f"Missing license for {name}")
        if "Unicode-3.0" in package["license"]:
            text = (path / "LICENSE-UNICODE").read_text(encoding="utf-8").strip()
            licenses.setdefault(text, []).append(name)
    for text, names in licenses.items():
        sections.append("\n".join(sorted(names)) + "\n\n" + text)
    return "\n\n\n".join(sections) + "\n"


def main():
    os.environ["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join([
        f"--remap-path-prefix={Path.home()}=home",
        f"--remap-path-prefix={ROOT}=source",
        "-Clink-arg=/PDBALTPATH:%_PDB%",
    ])
    cargo("build", "--locked", "--release", "--lib", "--bin", "companion", "--bin", "roundcheck-desktop")
    cargo("build", "--locked", "--release", "--manifest-path", "direct/Cargo.toml")
    packages = {}
    versions = set()
    for manifest in ("Cargo.toml", "direct/Cargo.toml"):
        result = cargo("metadata", "--locked", "--format-version", "1",
                       "--filter-platform", "x86_64-pc-windows-msvc",
                       "--manifest-path", manifest, capture=True)
        for package in json.loads(result)["packages"]:
            packages[package["id"]] = package
            if not package["source"]:
                versions.add(package["version"])
    if len(versions) != 1:
        raise ValueError("Check desktop and launcher versions")
    version = versions.pop()
    files = [TARGET / "roundcheck-desktop.exe", TARGET / "companion.exe",
             DIRECT / "roundcheck-launcher.exe", DIRECT / "roundcheck_direct.dll",
             ROOT / "LICENSE", ROOT / "scripts/Install FFmpeg.cmd",
             ROOT / "README.md", ROOT / "COMPANION.md", ROOT / "DEVELOPMENT.md"]
    texts = notices(packages.values())
    OUTPUT.mkdir(exist_ok=True)
    archive = OUTPUT / f"Roundcheck-{version}-windows-x64.zip"
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as z:
        for path in files:
            data = path.read_bytes()
            for local in (ROOT, Path.home()):
                for encoding in ("utf-8", "utf-16le"):
                    if str(local).encode(encoding).lower() in data.lower():
                        raise ValueError(f"Local build path in {path.name}")
            if path.suffix == ".cmd":
                data = data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
            if path.suffix == ".md":
                repo = f"https://github.com/Zeffuro/Roundcheck/blob/v{version}/".encode()
                images = f"https://raw.githubusercontent.com/Zeffuro/Roundcheck/v{version}/".encode()
                data = data.replace(b"](.github/", b"](" + images + b".github/")
                for folder in (b"src/", b"data/", b"scripts/", b"native/"):
                    data = data.replace(b"](" + folder, b"](" + repo + folder)
            z.writestr(path.name, data)
        z.writestr("NOTICES.txt", texts)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_suffix(".zip.sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
    print(f"{archive.name}  {digest}")


if __name__ == "__main__":
    main()
