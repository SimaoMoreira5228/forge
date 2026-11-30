#!/usr/bin/env python3
import argparse
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Optional

ROOT = Path(__file__).resolve().parent
CASES = ("cold", "warm", "touch", "edit_body", "edit_header")
BUCK1_CONFIG = "[cxx]\n  cc = /usr/bin/gcc\n  cxx = /usr/bin/g++\n  ld = /usr/bin/gcc\n  cflags = -g\n"


@dataclass
class Project:
    root: Path
    leaf: str
    header: str
    body_old: str
    targets: tuple
    counter: int = 0


@dataclass
class System:
    name: str
    command: list
    env: dict
    reset: Callable[[], None] = lambda: None
    configure: Optional[Callable[[], None]] = None
    results: dict = field(default_factory=dict)


def run(command: list, env: dict, cwd: Path) -> float:
    started = time.perf_counter()
    completed = subprocess.run(command, env=env, cwd=cwd, capture_output=True, text=True)
    elapsed = time.perf_counter() - started
    if completed.returncode != 0:
        tail = (completed.stdout + completed.stderr)[-400:]
        raise RuntimeError(f"{' '.join(command)} failed:\n{tail}")
    return elapsed


def replace_once(path: Path, old: str, new: str) -> None:
    text = path.read_text()
    if old not in text:
        raise RuntimeError(f"{old!r} not found in {path}")
    path.write_text(text.replace(old, new, 1))


def edit_body(project: Project) -> Callable[[], None]:
    project.counter += 1
    marker = f" + {project.counter}"
    path = project.root / project.leaf
    replace_once(path, project.body_old, project.body_old.rstrip(";") + marker + ";")
    return lambda: replace_once(path, project.body_old.rstrip(";") + marker + ";", project.body_old)


def edit_header(project: Project) -> Callable[[], None]:
    project.counter += 1
    declaration = f"\nint extra_declaration_{project.counter}(int);\n"
    path = project.root / project.header
    original = path.read_text()
    path.write_text(original + declaration)
    return lambda: path.write_text(original)


def measure(system: System, project: Project, repeats: int) -> dict:
    build = lambda: run(system.command, system.env, project.root)
    system.reset()

    started = time.perf_counter()
    if system.configure:
        system.configure()
        system.results["configure"] = time.perf_counter() - started

    system.results["cold"] = build()
    system.results["warm"] = statistics.median(build() for _ in range(repeats))

    def timed(prepare: Callable[[], Callable[[], None]]) -> float:
        samples = []
        for _ in range(repeats):
            undo = prepare()
            samples.append(build())
            undo()
            build()
        return statistics.median(samples)

    def touch_leaf() -> Callable[[], None]:
        os.utime(project.root / project.leaf, None)
        return lambda: None

    system.results["touch"] = timed(touch_leaf)
    system.results["edit_body"] = timed(lambda: edit_body(project))
    system.results["edit_header"] = timed(lambda: edit_header(project))
    return system.results


def build_systems(project: Project, env: dict, scratch: Path) -> list:
    root = project.root
    forge_bin = os.environ.get("FORGE_BIN", str(ROOT.parent / "target/release/forge"))
    forge_store = scratch / "forge-store"
    forge_env = dict(env, FORGE_STORE_DIR=str(forge_store))
    targets = list(project.targets)
    systems = []

    if Path(forge_bin).exists():
        systems.append(
            System(
                "forge",
                [forge_bin, "build"],
                forge_env,
                reset=lambda: (shutil.rmtree(root / "forge-out", True), shutil.rmtree(forge_store, True)),
            )
        )

    if shutil.which("cmake") and shutil.which("ninja"):
        systems.append(
            System(
                "cmake",
                ["ninja", "-C", "build"],
                env,
                reset=lambda: shutil.rmtree(root / "build", True),
                configure=lambda: run(
                    ["cmake", "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Debug", "-B", "build", "."], env, root
                ),
            )
        )

    if shutil.which("meson") and shutil.which("ninja"):
        systems.append(
            System(
                "meson",
                ["ninja", "-C", "builddir"],
                env,
                reset=lambda: shutil.rmtree(root / "builddir", True),
                configure=lambda: run(["meson", "setup", "--buildtype=debug", "builddir"], env, root),
            )
        )

    buck2 = os.environ.get("BUCK2_BIN") or shutil.which("buck2")
    if buck2:
        systems.append(
            System(
                "buck2",
                [buck2, "build", *targets],
                env,
                reset=lambda: (
                    subprocess.run([buck2, "kill"], env=env, cwd=root, capture_output=True),
                    shutil.rmtree(root / "buck-out", True),
                ),
            )
        )

    bazel = os.environ.get("BAZEL_BIN") or shutil.which("bazelisk") or shutil.which("bazel")
    if bazel:
        systems.append(
            System(
                "bazel",
                [bazel, "build", *targets],
                env,
                reset=lambda: subprocess.run([bazel, "shutdown"], env=env, cwd=root, capture_output=True),
            )
        )

    return systems


def buck1_system(project: Project, env: dict, scratch: Path) -> Optional[tuple]:
    binary = os.environ.get("BUCK1_BIN")
    java_home = os.environ.get("BUCK1_JAVA_HOME")
    python_dir = os.environ.get("BUCK1_PYTHON_DIR")
    if not (binary and java_home and python_dir):
        return None

    mirror = scratch / "buck1"
    shutil.copytree(
        project.root,
        mirror,
        ignore=shutil.ignore_patterns(
            "buck-out", "bazel-*", "build", "builddir", "forge-out", "MODULE.bazel*", "toolchains", ".buckconfig"
        ),
    )
    (mirror / ".buckconfig").write_text(BUCK1_CONFIG)
    (mirror / ".buckroot").touch()

    buck1_env = dict(
        env,
        JAVA_HOME=java_home,
        PATH=f"{python_dir}:{java_home}/bin:{env['PATH']}",
    )
    mirror_project = Project(
        mirror, project.leaf, project.header, project.body_old, project.targets
    )
    system = System(
        "buck1",
        [binary, "build", *project.targets],
        buck1_env,
        reset=lambda: (
            subprocess.run([binary, "kill"], env=buck1_env, cwd=mirror, capture_output=True),
            shutil.rmtree(mirror / "buck-out", True),
        ),
    )
    return system, mirror_project


def print_table(project_name: str, systems: list) -> None:
    print(f"\n{project_name}: median seconds")
    print(f"{'system':<8}" + "".join(f"{case:>13}" for case in ("configure",) + CASES))
    for system in systems:
        cells = [system.results.get(case) for case in ("configure",) + CASES]
        row = "".join(f"{'-' if value is None else f'{value:.2f}':>13}" for value in cells)
        print(f"{system.name:<8}{row}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Compare build systems on identical C sources.")
    parser.add_argument("project", nargs="?", type=Path, default=ROOT / "app")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--only", help="comma separated system names")
    args = parser.parse_args()

    root = args.project.resolve()
    generated = (root / "lib0").is_dir()
    if generated:
        project = Project(root, "lib1/f3.c", "lib0/lib0.h", "y += lib0_f3(x);", ("//:app",))
    else:
        project = Project(root, "lib/math.c", "lib/math.h", "return a + b + 0;", ("//:hello", "//:math_test"))

    env = dict(os.environ, CCACHE_DISABLE="1", CC=os.environ.get("CC", "/usr/bin/gcc"))
    wanted = set(args.only.split(",")) if args.only else None

    with tempfile.TemporaryDirectory(prefix="forge-bench-") as scratch_name:
        scratch = Path(scratch_name)
        pairs = [(system, project) for system in build_systems(project, env, scratch)]
        buck1 = buck1_system(project, env, scratch)
        if buck1:
            pairs.append(buck1)

        measured = []
        for system, system_project in pairs:
            if wanted and system.name not in wanted:
                continue
            print(f"measuring {system.name}...", flush=True)
            measure(system, system_project, args.repeats)
            measured.append(system)

    print_table(root.name, measured)


if __name__ == "__main__":
    main()
