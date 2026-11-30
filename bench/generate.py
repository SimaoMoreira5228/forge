#!/usr/bin/env python3
import argparse
import shutil
from pathlib import Path


def write_sources(out: Path, libs: int, files: int) -> None:
    for lib in range(libs):
        directory = out / f"lib{lib}"
        directory.mkdir(parents=True)

        declarations = "".join(f"int lib{lib}_f{n}(int x);\n" for n in range(files))
        (directory / f"lib{lib}.h").write_text(
            f"#pragma once\nint lib{lib}_all(int x);\n{declarations}"
        )

        for n in range(files):
            previous_include = f'#include "lib{lib - 1}/lib{lib - 1}.h"\n' if lib else ""
            previous_call = f"y += lib{lib - 1}_f{n}(x);" if lib else ""
            (directory / f"f{n}.c").write_text(
                f'#include "lib{lib}/lib{lib}.h"\n{previous_include}'
                f"int lib{lib}_f{n}(int x) {{ int y = x * {n + 3} + {lib}; {previous_call} return y; }}\n"
            )

        calls = "".join(f"s += lib{lib}_f{n}(x);\n" for n in range(files))
        (directory / "all.c").write_text(
            f'#include "lib{lib}/lib{lib}.h"\n'
            f"int lib{lib}_all(int x) {{\nint s = 0;\n{calls}return s;\n}}\n"
        )

    (out / "app").mkdir()
    (out / "app" / "main.c").write_text(
        '#include <stdio.h>\n'
        f'#include "lib{libs - 1}/lib{libs - 1}.h"\n'
        f'int main(void) {{ printf("%d\\n", lib{libs - 1}_all(2)); return 0; }}\n'
    )


def write_forge(out: Path, libs: int) -> None:
    (out / "FORGE_ROOT").write_text(
        '[project]\nname = "generated"\n\n[discovery]\ninclude = ["."]\n\n'
        '[toolchains.gcc]\nfrom = "path"\npath = "/usr"\n'
    )

    sections = []
    for lib in range(libs):
        headers = f"\"${{glob('lib{lib}/*.h')}}\""
        dependency = ""
        if lib:
            headers += f", \"${{glob('lib{lib - 1}/*.h')}}\""
            dependency = f'deps = ["lib{lib - 1}"]\n'
        sections.append(
            f"[library.lib{lib}]\n"
            f'visibility = "public"\n'
            f"srcs = [\"${{glob('lib{lib}/*.c')}}\"]\n"
            f"hdrs = [{headers}]\n"
            f'includes = ["."]\n'
            f"{dependency}"
        )
    sections.append(
        f'[binary.app]\ndeps = ["lib{libs - 1}"]\nsrcs = ["app/main.c"]\ncompiler = "gcc"\n'
    )
    (out / "FORGE.toml").write_text("\n".join(sections))


def write_cmake(out: Path, libs: int) -> None:
    lines = ["cmake_minimum_required(VERSION 3.20)", "project(generated C)"]
    for lib in range(libs):
        lines.append(f"file(GLOB SOURCES{lib} lib{lib}/*.c)")
        lines.append(f"add_library(lib{lib} STATIC ${{SOURCES{lib}}})")
        lines.append(f"target_include_directories(lib{lib} PUBLIC .)")
        if lib:
            lines.append(f"target_link_libraries(lib{lib} PUBLIC lib{lib - 1})")
    lines.append("add_executable(app app/main.c)")
    lines.append(f"target_link_libraries(app lib{libs - 1})")
    (out / "CMakeLists.txt").write_text("\n".join(lines) + "\n")


def write_meson(out: Path, libs: int, files: int) -> None:
    lines = ["project('generated', 'c')", "inc = include_directories('.')"]
    for lib in range(libs):
        sources = ", ".join(f"'lib{lib}/f{n}.c'" for n in range(files))
        link = f", link_with: lib{lib - 1}" if lib else ""
        lines.append(
            f"lib{lib} = static_library('lib{lib}', [{sources}, 'lib{lib}/all.c'], "
            f"include_directories: inc{link})"
        )
    lines.append(
        f"executable('app', 'app/main.c', include_directories: inc, link_with: lib{libs - 1})"
    )
    (out / "meson.build").write_text("\n".join(lines) + "\n")


def write_bazel(out: Path, libs: int) -> None:
    (out / "MODULE.bazel").write_text(
        'module(name = "generated")\nbazel_dep(name = "rules_cc", version = "0.2.26")\n'
    )
    lines = ['load("@rules_cc//cc:defs.bzl", "cc_binary", "cc_library")']
    for lib in range(libs):
        deps = f'deps = [":lib{lib - 1}"], ' if lib else ""
        lines.append(
            f'cc_library(name = "lib{lib}", srcs = glob(["lib{lib}/*.c"]), '
            f'hdrs = glob(["lib{lib}/*.h"]), includes = ["."], {deps}'
            f'visibility = ["//visibility:public"])'
        )
    lines.append(f'cc_binary(name = "app", srcs = ["app/main.c"], deps = [":lib{libs - 1}"])')
    (out / "BUILD.bazel").write_text("\n".join(lines) + "\n")


def write_buck(out: Path, libs: int) -> None:
    lines = []
    for lib in range(libs):
        deps = f', deps = [":lib{lib - 1}"]' if lib else ""
        lines.append(
            f'cxx_library(name = "lib{lib}", srcs = glob(["lib{lib}/*.c"]), '
            f'headers = glob(["lib{lib}/*.h"]), '
            f'exported_headers = {{"lib{lib}/lib{lib}.h": "lib{lib}/lib{lib}.h"}}, '
            f'preferred_linkage = "static", visibility = ["PUBLIC"]{deps})'
        )
    lines.append(f'cxx_binary(name = "app", srcs = ["app/main.c"], deps = [":lib{libs - 1}"])')
    (out / "BUCK").write_text("\n".join(lines) + "\n")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate a chained C project for every build system.")
    parser.add_argument("out", type=Path)
    parser.add_argument("--libs", type=int, default=20)
    parser.add_argument("--files", type=int, default=25)
    args = parser.parse_args()

    shutil.rmtree(args.out, ignore_errors=True)
    args.out.mkdir(parents=True)
    write_sources(args.out, args.libs, args.files)
    write_forge(args.out, args.libs)
    write_cmake(args.out, args.libs)
    write_meson(args.out, args.libs, args.files)
    write_bazel(args.out, args.libs)
    write_buck(args.out, args.libs)

    template = Path(__file__).parent / "app"
    for name in (".buckconfig", ".buckroot"):
        shutil.copy(template / name, args.out / name)
    shutil.copytree(template / "toolchains", args.out / "toolchains")


if __name__ == "__main__":
    main()
