# bench/

One tiny C program (library + binary + test, identical sources for every
system), described for five build systems side by side, plus a script that
times them all the same way.

## Layout

```
bench/
  measure.py   # configure / cold / warm / touch / body edit / header edit, median of N
  generate.py  # chained C project (N libs x M files) with a build file per system
  app/         # tiny lib + bin + test, identical sources for every system
    FORGE_ROOT, FORGE.toml     # forge (system gcc, no downloads)
    CMakeLists.txt             # cmake (Ninja generator)
    meson.build                # meson (ninja backend)
    BUILD.bazel, MODULE.bazel  # bazel (rules_cc from the network once)
    BUCK, .buckconfig, .buckroot, toolchains/BUCK  # buck2 (bundled prelude)
```

Each tool only reads its own files and writes to its own output directory, so
they do not disturb each other. Forge runs against an isolated store
(`FORGE_STORE_DIR`) that is wiped before the cold case, and every edit case
uses content that was never built before, so no cache can answer it.

## Running

```sh
cargo build --release -p forge
python3 bench/measure.py                      # tiny app
python3 bench/generate.py /tmp/chain --libs 20 --files 25
python3 bench/measure.py /tmp/chain --repeats 5
python3 bench/measure.py --only forge,buck2
```

Tools are taken from `$FORGE_BIN` (default `target/release/forge`),
`$BUCK2_BIN`, `$BAZEL_BIN`, else `PATH`; missing tools are skipped. Buck1 runs
only when `$BUCK1_BIN`, `$BUCK1_JAVA_HOME` (JDK 8) and `$BUCK1_PYTHON_DIR` (a
directory whose `python` is 3.9 or older) are all set. `CC` defaults to
`/usr/bin/gcc` and `CCACHE_DISABLE=1` is forced.
