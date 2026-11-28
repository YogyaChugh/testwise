<p align="center"><img src="assets/logo.svg" alt="testwise logo: a wise owl peeking over a checklist" width="160"></p>

# testwise

Run only the tests your change can affect, for Gradle builds (Kotlin and Java).

testwise reads the compiled classes of your build, works out which test classes can reach the code you changed, and runs only those. It remembers every pass, so the same code is not tested twice on one machine. The answer is a few lines long; the details come when you ask for them.

It is made for people who want a fast answer after an edit, and for coding agents that run tests many times an hour, read every line of the output, and often work in several copies of the same project at once.

## Why

One real build, measured: 14 Gradle modules, Kotlin and Java, 602 test classes.

- A change to one module ran 135 of the 602 test classes in 162 s. The full run took 483 s.
- A fresh copy of the same commit was served entirely from the stored results.
- A six-change correctness check found no missed test. (A few timing-sensitive tests flip between runs on their own, in plain Gradle too, so a comparison of two runs needs a rerun before it is read.)

The saving depends on where you change code. A change in a module that most others depend on reaches most tests, and then most of them run. That is the price of not missing one.

## Install

testwise is one program. Build it from source with a recent Rust toolchain:

```
git clone https://github.com/YogyaChugh/testwise
cd testwise
cargo build --release
```

The program is `target/release/testwise` (`testwise.exe` on Windows). Put it on your path. Or skip the build: ready programs for Windows, macOS (Apple silicon) and Linux are on the [Releases page](https://github.com/YogyaChugh/testwise/releases/latest).

You also need Java and Gradle for the projects you test. testwise uses your project's own `gradlew`.

## Quick start

Go into a Gradle project and run:

```
testwise test                    # run the tests your changes can affect
testwise affected                # show which tests would run, and run nothing
testwise test --since main       # take the changes from git diff against a ref
testwise test --all              # run every test
testwise why t3                  # why a test was picked (the id is in the answer)
```

You change three files and type `testwise test`:

```
$ testwise test
3 changed files -> 4 of 41 test classes picked (37 skipped as unaffected, 1 served from the store)
ran 3 test classes in 18 s: 11 passed, 1 failed, 1 flaky

FAILED  OrderTotalTest > appliesDiscountOnce   expected: <90> but was: <81>   (run r17, t3)
FLAKY   CacheTest > evictsOldest   passed on retry   (run r17, t9)

more: testwise show r17 t3 | testwise why t3 | testwise log r17 t3
```

The first answer is always short. If you want the stack trace, the output of one test, or the reason a test was picked, you ask for it by the id in the answer (`t3`). Nothing is run again to answer.

The first run in a folder runs every test, because testwise has nothing to compare with yet. After that it compares your files with the state of the last run and picks from there.

On first use testwise starts a small background process (the daemon). It keeps the queue and the result store for the whole machine, uses under 10 MB of memory while idle (7 MB measured), and stops by itself after thirty minutes without a request. `testwise stop` stops it now. `--no-daemon` does the work in the program you typed instead.

## How it decides what to run

testwise reads the compiled classes of your build. For every test class it works out which project classes the test can reach: classes it names in its code, signatures and annotations, and the classes those use, followed across modules. When a source file changes, testwise finds the classes compiled from it and picks the tests that reach any of them.

When it is not sure, it runs more, never less.

| What changed | What runs |
|---|---|
| A source file of a main source set | Tests that reach a class compiled from it |
| A test source file | That test, and the tests that use it as a helper |
| A resource file | All tests of that module and of the modules above it |
| A file a test task declares as an input (a file, or anything inside a folder it declares, in any module) | All tests of that task |
| A build file, `gradle.properties`, a version catalog, the wrapper | Everything |
| Any other file inside a module | All tests of that module |
| A file outside every module | Everything |

Some things do not show in compiled classes, so testwise widens the pick instead of guessing:

- **Constants.** Java copies a `static final` number or string, and Kotlin copies a `const val`, into the code that uses it. A class that declares one is marked, and a change to it runs every test of the modules above.
- **Inline functions.** Kotlin copies an `inline fun` into its callers. A source file that declares one is treated like a constant. testwise finds them by scanning the source, and it errs towards finding too many.
- **A source file that is compiled in more than one module**, or that a test task of another module reads: it belongs to every one of them, not only to the module whose folder it is in.
- **A source file whose classes no test reaches.** It may write a generated file or be loaded by a name made at run time, so every test of its module and the modules above is picked.
- **Reflection and dynamic loading.** A test that calls, itself or through a project class it reaches, `Class.forName`, `ClassLoader.loadClass`, `ServiceLoader`, a `MethodHandles` lookup, `java.lang.reflect.Proxy` or Kotlin's `kotlin.reflect.full`, may load a class that no class file names. Such a test is treated as able to reach every class of its own module and every main class of the modules it depends on, so it runs whenever any of them changes. `testwise why` says so: `uses reflection (ServiceLoader in app.ServiceTest), so it runs for any change in :app, :lib`.
- **A source file with no known class.** A new file, or a file that did not compile, runs all tests of its module and the modules above it.
- **A test with no stored passing result** always runs. A red run followed by no edit is still red.

A class name written as text, such as `Class.forName("app.Plugin")`, is read as a reference. What testwise cannot see is a class loaded by code outside the project (a library or framework that scans the classpath or reads a name from a file), and a file read by a path made at run time. For those you have three tools. The resource and task-input rules above cover files. You can list a link yourself in `testwise.toml`:

```toml
[edges]
"src/main/kotlin/app/Plugin.kt" = ["PluginTest"]

[full-run]
every = 20

# files the build reads as data (a list its build script turns into test inputs): a change runs everything
build-files = ["tools/test-list.txt"]
```

And `testwise test --all` runs every test. With `every = 20` testwise does that by itself on every 20th run, and if a test fails in a full run that the changes since the last run did not pick, it says so loudly (`SELECTION MISS`). That is a bug in selection, and you should hear about it.

## How results are remembered

Every test class gets a fingerprint: a hash of its own class, every class it reaches, the resource files of the modules it reaches, the inputs its test task declares, the contents of every library jar on its classpath, the JDK, the JVM arguments and the test framework version. No path from your machine goes into it.

A library is fingerprinted by its contents, not its name, so a `-SNAPSHOT` dependency or a local jar that is replaced under the same name runs its tests again. Each jar is read once and its hash remembered by path, size and modification time in `~/.testwise/file-hashes.json`, so a run does not read every library again.

A pass is stored under its fingerprint in `~/.testwise/store/`, which every checkout on the machine shares. Ask again with the same code from any folder and the answer comes from the store. Failures are stored too, but a stored failure is never trusted: it runs again. A failed test is retried once; if it passes the second time, it is reported as flaky, not as passed, and remembered (`testwise flaky`).

## Many requests on one machine

All requests go through one queue. A request waits until free memory is above 3 GB and fewer than one run per 4 GB of memory is going. If another request is already running the same test, yours waits for that run instead of starting a second. A newer request from the same folder replaces an older one that has not started. If nothing is running and memory is still short after a minute, the next request starts anyway, since waiting longer would free nothing. Put these in `~/.testwise/config.toml`:

```toml
idle_minutes = 30
max_runs = 2
min_free_mb = 3072
starve_after_seconds = 60
```

## Commands

| Command | Gives |
|---|---|
| `testwise test [paths...] [--since <git ref>] [--all]` | The summary above. By default the changes are your files against the last run |
| `testwise affected [paths...] [--since <git ref>] [--all]` | What would run, and nothing is run |
| `testwise verify [paths...] [--since <git ref>]` | Runs the picked tests and then every test, and reports each test whose result changed although it was not picked (a miss). Exit code 1 on a miss |
| `testwise why <test>` | The changed file and the chain of classes that made this test run |
| `testwise show <run> <test>` | The message and the stack, without framework frames, and the first lines of output |
| `testwise log <run> <test> [--lines 40-80] [--grep text]` | A slice of the test's output |
| `testwise status` | Queue, running jobs, free memory, size of the store |
| `testwise flaky` | Tests seen flaky, and how often |
| `testwise stop` | Stops the daemon |

Every command also takes `-P<name>` or `-P<name>=<value>` (repeatable), which testwise gives to every Gradle run it makes, for a build whose test tasks have optional tests (`testwise test -Pslow`). Without it testwise adds nothing, so the optional tests stay off. A property is part of every fingerprint, so an answer from a run without it is never reused for a run with it.

Test classes with nested classes (JUnit 5 `@Nested`) are one class to testwise: they run with the class around them and are reported under it, as `Inner > case`. The classes to run go to Gradle in a file, so a build with any number of test classes works on a system with a short command-line limit.

Every command takes `--json`. The exit code is 0 when all is well and 1 when a test failed, the project did not compile, or the command could not run.

## Checking the picks in CI

To trust selection on your own project, check it there. `testwise verify` works out the picks for a change, runs the picked tests, then runs every test, and compares each result with the last full run (`testwise test --all`, a scheduled full run, or an earlier `verify`). A test that was not picked but whose result changed is a suspected miss. It runs once more on the same code: if it flips back, it is reported as flaky; if it keeps its new result, it is a miss, and the exit code is 1.

```
$ testwise verify
verify: 2 changed files -> 4 of 41 test classes picked; all 41 ran (compared with the full run r12)
full run: 1 of 41 test classes failed

MISS    app.PluginTest   passed in r12, failed now and again on a rerun; selection skipped it   (testwise why PluginTest)
FLAKY   app.CacheTest   failed in the full run, passed on a rerun of the same code

1 miss: selection skipped a test whose result changed. This is a bug in selection, or a link to list in testwise.toml.
```

The change it checks is the one since that last full run, so the two match. Paths or `--since <git ref>` name another change. With no earlier full run in the folder, a test that was not picked and fails counts as a miss. `--json` gives the same facts to a program.

A GitHub Actions workflow with a fast job on every push and a check every night. The cache keeps `~/.testwise` (the stored results and the state of the last run) between runs. A test is skipped only when a clean pass is stored for exactly the same code, so a cache from an older commit can make a run faster, never wrong.

```yaml
name: tests

on:
  push:
  schedule:
    - cron: "0 3 * * *" # every night

jobs:
  tests:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-java@v4
        with:
          distribution: temurin
          java-version: 21
      - name: Install testwise
        run: |
          curl -fsSL https://github.com/YogyaChugh/testwise/releases/download/v0.1.2/testwise-v0.1.2-x86_64-unknown-linux-gnu.tar.gz | tar -xz -C "$RUNNER_TEMP"
          echo "$RUNNER_TEMP/testwise-v0.1.2-x86_64-unknown-linux-gnu" >> "$GITHUB_PATH"
      - uses: actions/cache@v4
        with:
          path: ~/.testwise
          key: testwise-${{ runner.os }}-${{ github.sha }}
          restore-keys: testwise-${{ runner.os }}-
      - name: Run the tests the change can affect
        if: github.event_name == 'push'
        run: testwise test --no-daemon
      - name: Check the picks against a full run
        if: github.event_name == 'schedule'
        run: testwise verify --no-daemon
```

Without a scheduled job, `every = N` in `testwise.toml` does a lighter version of the same: every Nth `testwise test` runs every test and reports `SELECTION MISS` for a test that failed although the changes did not pick it.

## FAQ

**Can it give a wrong green?**
It is built so that it should not: when it is not sure a test is unaffected, it runs it. The honest limit is a link that no compiled class shows (see above). That is why `--all` and the scheduled full run exist.

**Does anything leave my machine?**
No. There is no telemetry, no account and no cloud. The daemon listens on the local address only, and a random token in `~/.testwise/daemon.json` protects it. The only network traffic is what Gradle itself does to download your dependencies.

**Does it change my build?**
No. It passes Gradle a small init script on the command line. The script reads the project's structure and sets one report option (output per test case, so `log` can work). Nothing is written to your build files.

**Which projects work?**
Gradle projects on the JVM, Kotlin and Java, with JUnit 4 or JUnit 5. The Gradle part is an adapter, so other build tools can come later.

**Where is everything it stores?**
In `~/.testwise` (or the folder named by `TESTWISE_HOME`). Delete the folder to forget everything.

## Limits

- Only Gradle builds are supported, with JUnit 4 or JUnit 5 and Kotlin or Java. Only JUnit XML result files are read.
- The correctness check compared only the Gradle `test` tasks of the build above, not other test tasks, and did not run optional (heavy) tests. Six real changes is a small sample.
- The class graph is coarse. A change in a low module picks most tests. testwise has no method-level reach.
- Gradle's own build cache already makes a repeated plain run of unchanged modules fast, so against a warm Gradle the saving is smaller than against a cold full run.
- A link that no compiled class shows is invisible: a project class loaded by a library or framework (the reflection rule above sees only calls in the project's own classes), a file read by a path made at run time. Use `testwise.toml`, declared task inputs, or `--all` for these.
- A test that uses reflection runs for every change in its own module and the modules below it, even when the class it loads did not change. That is the price of not missing one.
- Compiling still takes time. A fresh copy answered from the store still had to compile its classes first (119 s on the build above).
- Not built yet: the MCP server and running on another machine.
- The build above was measured on a Windows laptop.

## License

Apache License 2.0. See `LICENSE`.
