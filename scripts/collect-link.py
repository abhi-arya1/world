#!/usr/bin/env python3
"""Capture rustc's LTO Mach-O object + builtins + Apple frameworks for zero-SDK Linux->macOS packaging."""
import os, pathlib, shutil, sys

args = sys.argv[1:]
kit = pathlib.Path(os.environ["WORLD_LINK_KIT"])
objects = [a for a in args if a.endswith(".o")]
archives = [a for a in args if a.endswith((".rlib", ".a"))]
if len(objects) != 1 or len(archives) != 1 or "libcompiler_builtins-" not in archives[0]:
    raise SystemExit(f"unexpected LTO inputs: {objects}, {archives}")
shutil.copyfile(objects[0], kit / "world.o")
shutil.copyfile(archives[0], kit / "builtins.a")
frameworks = sorted({args[i + 1] for i, a in enumerate(args) if a == "-framework"})
if not frameworks or any(not f.isalnum() for f in frameworks):
    raise SystemExit(f"unexpected frameworks: {frameworks}")
(kit / "frameworks").write_text("".join(f"-framework {f}\n" for f in frameworks))
pathlib.Path(args[args.index("-o") + 1]).write_text("link kit captured\n")
