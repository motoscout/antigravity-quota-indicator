#!/usr/bin/env python3
"""Package antigravity-quota-indicator into a deterministic tar.gz bundle."""

import gzip
import io
import os
import sys
import tarfile


def add_file(tf: tarfile.TarFile, src_path: str, arcname: str, mode: int) -> None:
    with open(src_path, "rb") as f:
        data = f.read()
    info = tarfile.TarInfo(name=arcname)
    info.size = len(data)
    info.mode = mode
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    info.mtime = 0
    tf.addfile(info, io.BytesIO(data))


def main() -> int:
    if len(sys.argv) != 8:
        print(
            "Usage: package_plugin.py <binary> <run.sh> <plugin.json> <mcp_config.json> <logo.svg> <README.md> <out.tar.gz>",
            file=sys.stderr,
        )
        return 1

    binary, run_sh, plugin_json, mcp_config, logo_svg, readme_md, out_path = sys.argv[1:8]

    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tf:
                add_file(tf, plugin_json, "plugin.json", 0o644)
                add_file(tf, mcp_config, "mcp_config.json", 0o644)
                add_file(tf, logo_svg, "assets/logo.svg", 0o644)
                add_file(tf, readme_md, "README.md", 0o644)
                add_file(tf, run_sh, "bin/run.sh", 0o755)
                add_file(tf, binary, "bin/quota_mcp_server", 0o755)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
