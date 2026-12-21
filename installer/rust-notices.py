"""Collect license notices for the target-specific Rust dependency graph."""

import json
import re
import sys
from pathlib import Path


def main():
    metadata = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8-sig"))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    pending = [root]
    included = set()
    while pending:
        package_id = pending.pop()
        if package_id in included:
            continue
        included.add(package_id)
        for dependency in nodes[package_id]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                pending.append(dependency["pkg"])

    lines = ["DSDPİ Rust dependency license notices", ""]
    for package_id in sorted(included - {root}, key=lambda key: (packages[key]["name"], packages[key]["version"])):
        package = packages[package_id]
        directory = Path(package["manifest_path"]).parent
        lines.extend((
            "=" * 74,
            f"{package['name']} {package['version']} — {package.get('license') or 'See license file'}",
            package.get("repository") or f"https://crates.io/crates/{package['name']}",
            "Authors: " + ", ".join(package.get("authors", [])),
            "",
        ))
        files = {
            path for path in directory.iterdir()
            if path.is_file() and re.match(r"(?i)^(license|licence|notice|copying|copyright)([._-]|$)", path.name)
        }
        if package.get("license_file"):
            files.add(directory / package["license_file"])
        for license_dir in (directory / "LICENSES", directory / "licenses"):
            if license_dir.is_dir():
                files.update(path for path in license_dir.rglob("*") if path.is_file())
        if not files:
            lines.append("See RUST-NOTICE-SUPPLEMENT.txt for upstream notices absent from the crate archive.")
        for path in sorted(files):
            lines.extend((str(path.relative_to(directory)), path.read_text(encoding="utf-8", errors="replace"), ""))
    Path(sys.argv[2]).write_text("\n".join(lines), encoding="utf-8")


if __name__ == "__main__":
    main()
