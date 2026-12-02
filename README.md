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

A second measurement, on a build of 14 tightly connected modules (about 630 test classes), replayed 11 real consecutive changes against plain full Gradle runs:

- No real miss: every test whose result changed was picked. Five apparent misses were timing-sensitive tests that passed when rerun alone on the same code.
- Little or no saving. Most changes reached 65% to 95% of the test classes, and then testwise can be slower than plain Gradle: 180 of 633 classes took 179 s against 306 s, but 600 of 636 took 493 s against 230 s.

The saving depends on where you change code. It is largest when a change stays inside a leaf module, one that few others depend on. In a tightly connected build most changes reach most tests, and then most of them run. That is the price of not missing one.

The first run in a fresh folder runs every test, since there is nothing to compare with yet (a second copy of a commit already tested on the machine is answered from the store).

### Where the time goes

testwise's own work, apart from Gradle, takes a few seconds a call. On a generated build of 15 tightly connected Java modules with 4,500 classes, 900 test classes and about 11,000 files (Windows), one call took:

| | testwise 0.1.3 | testwise 0.1.4 |
|---|---|---|
| a call with nothing changed | 236 s | 8 s, 3 s of it Gradle's compile check |
| a change that picks 659 of the 900 test classes | 172 s | 54 s, against 36 to 55 s for plain `gradle test --rerun` |
| the first run in a fresh folder | 386 s | 95 s, against 36 to 55 s for plain Gradle |

Most of the old time was the fingerprints: each test walked the class graph by name and listed and hashed the resource folders of every module it reached, so a build of many tests and many resources did the same work hundreds of times. Now the class graph is walked by number, each folder is read once per call, and a file is hashed again only when its size or time changed. The first run in a folder still reads every project file and every class file once, which on Windows waits for the virus scanner the first time; testwise does it on several threads.

When most tests run, testwise costs more than plain Gradle for three reasons:

- **It reruns every test it picks.** Plain Gradle skips a test task whose declared inputs did not change, or takes its result from the build cache. testwise does not trust either for its answer: a file a test reads without declaring it, a link listed in `testwise.toml`, or a build that marks its tests as up to date would give a stale green. Its own store serves a stored pass only for exactly the same code, per test class.
- **It compiles before it picks**, in a Gradle call of its own, because the picks come from the compiled classes. That is one more start of the build (1.6 s on a small build; more where configuring the build is slow).
- **It reads every result file Gradle writes.** On Windows the first read of a file that was just written waits for the virus scanner (about 9 ms a file measured), so testwise reads and stores results on several threads.

The per-class filter that tells Gradle which classes to run costs almost nothing: on a build of 400 test classes, a run with all 400 named took 6.9 to 7.6 s and a plain run 6.6 to 6.9 s. A task all of whose classes are picked (every task, on the first run) gets no filter at all: Gradle runs it as it would without testwise, and testwise reads its result files. A task most of whose classes are picked is still filtered, since running the others too would cost their whole run time to save a fraction of a second. Every `testwise test --json` answer lists how long each step took (`timings`): `files`, `model`, `compile`, `index`, `select`, `fingerprint` and `store` before the tests, `gradle` for the run itself, and `results` and `record` after it.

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

On first use testwise starts a small background process (the daemon). It keeps the queue and the result store for the whole machine, uses under 10 MB of memory while idle (7 MB measured), and stops by itself after thirty minutes without a request. `testwise stop` stops it now. `--no-daemon` does the work in the program you typed instead. The program and the daemon must be the same version: after an upgrade, a command that finds the old daemon still running says so, and `testwise stop` ends it.

## How it decides what to run

testwise reads the compiled classes of your build. For every test class it works out which project classes the test can reach: classes it names in its code, signatures and annotations, and the classes those use, followed across modules. When a source file changes, testwise finds the classes compiled from it and picks the tests that reach any of them.

When it is not sure, it runs more, never less.

| What changed | What runs |
|---|---|
| A source file of a main source set | Tests that reach a class compiled from it |
| A test source file | That test, and the tests that use it as a helper |
| A resource file | All tests of that module and of the modules above it |
| A file a test task declares as an input (a file, or anything inside a folder it declares, in any module) | All tests of that task, or only those `testwise.toml` names under `[inputs]` |
| A build file, `gradle.properties`, a version catalog, the wrapper | Everything |
| Any other file inside a module | All tests of that module |
| A file outside every module | Everything |

Some things do not show in compiled classes, so testwise widens the pick instead of guessing:

- **Constants and inline functions.** Java copies a `static final` number or string, and Kotlin copies a `const val` and the body of an `inline fun`, into the code that uses it, and that code no longer names where it came from. But it is compiled again when the value changes, so its bytecode changes. testwise keeps the hash of every class's bytecode from the last run, and a change to a file that declares a constant or an inline function runs the tests that reach the classes compiled again: `Quota was compiled again with new bytecode: QuotaTest -> Quota`. Any class whose bytecode changed although its source did not (code a tool generated, say) is handled the same way. Without that record (the first run after an upgrade, or a change named by paths or `--since`), the change runs every test of its module and the modules above, and `why` names the constant or function found (`declares Limits.MAX`). Inline functions are found by scanning the source, comments and strings left out.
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

# for a file or folder a test task declares as an input: the tests of that task that read it
[inputs]
"core/testdata/parser" = ["ParserTest", "LexerTest"]
```

A change to a declared input runs every test of its task, since nothing in the classes shows which test reads which file. `[inputs]` narrows that: a change under `core/testdata/parser` then runs `ParserTest` and `LexerTest`, and only their fingerprints hold those files. It is your word, so a test that reads the folder but is not listed would be missed; `testwise verify` finds such a test.

And `testwise test --all` runs every test. With `every = 20` testwise does that by itself on every 20th run, and if a test fails in a full run that the changes since the last run did not pick, it says so loudly (`SELECTION MISS`). That is a bug in selection, and you should hear about it.

## How results are remembered

Every test class gets a fingerprint: a hash of its own class, every class it reaches, the resource files of the modules it reaches (as written and as processed), the inputs its test task declares, the contents of every library jar on its classpath, the JDK, the JVM arguments, system properties, environment and working folder of the test task, its filters, and the test framework version. No path from your machine goes into it. A file's hash is remembered by path, size and modification time, so a call reads again only the files that changed.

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

Every command also takes `-P<name>` or `-P<name>=<value>` (repeatable), which testwise gives to every Gradle run it makes, for a build whose test tasks have optional tests (`testwise test -Pheavy`). Without it testwise adds nothing, so the optional tests stay off. The build is read again with the property, and what it changes for the tests (a system property, a JVM argument, the environment, a filter) changes the fingerprints, so no answer from a run without it is reused where it matters. A JUnit tag filter counts by what it does to each class: if `-Pheavy` only lifts `excludeTags("heavy")`, the classes with a `heavy` tag (on the class, a method, a superclass, a nested class, or an annotation of yours that carries it) run again, and the others keep their stored answers. A class with an annotation from a library outside Java, Kotlin and JUnit counts the whole filter, since that annotation could carry a tag. What a property cannot reach this way is a file the build writes for the tests without declaring it; declare it as an input.

A class all of whose tests a filter leaves out gets no result file from Gradle. testwise reports it as skipped, not failed, when Gradle says the task ran and passed; otherwise it is a failure, since a test JVM that crashed leaves no result file either.

Test classes with nested classes (JUnit 5 `@Nested`) are one class to testwise: they run with the class around them and are reported under it, as `Inner > case`. The classes to run go to Gradle in a file, so a build with any number of test classes works on a system with a short command-line limit.

Every command takes `--json`. The exit code is 0 when all is well and 1 when a test failed, the project did not compile, or the command could not run.

## Checking the picks in CI

To trust selection on your own project, check it there. `testwise verify` works out the picks for a change, runs the picked tests, then runs every test, and compares each result with the last full run (`testwise test --all`, a scheduled full run, or an earlier `verify`). A test that was not picked but whose result changed is a suspected miss. It runs once more on the same code: if it flips back, it is reported as flaky; if it keeps its new result, it is a miss, and the exit code is 1.

```
$ testwise verify
verify: 2 changed files -> 4 of 41 test classes picked; all 41 ran (compared with the full run r12)
full run: 1 of 41 test classes failed

MISS    app.PluginTest   passed in r12, failed now and again on a rerun; selection skipped it   (testwise why PluginTest)
          loadsPlugins(): passed -> failed
FLAKY   app.CacheTest   failed in the full run, passed on a rerun of the same code
          evictsOldest(): failed -> passed

1 miss: selection skipped a test whose result changed. This is a bug in selection, or a link to list in testwise.toml.
```

Results are compared case by case, so a class that failed before and fails now, but in another case, counts as changed, and each class line is followed by the cases that changed. A class that fails in the full run but passes when it runs separately (alone with the picked tests, or on the rerun) is reported as flaky and not counted as failed.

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
          curl -fsSL https://github.com/YogyaChugh/testwise/releases/download/v0.1.4/testwise-v0.1.4-x86_64-unknown-linux-gnu.tar.gz | tar -xz -C "$RUNNER_TEMP"
          echo "$RUNNER_TEMP/testwise-v0.1.4-x86_64-unknown-linux-gnu" >> "$GITHUB_PATH"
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

## How it compares

Running only the tests a change can affect is an old idea, under several names: regression test selection, test impact analysis, predictive test selection. The authors of Ekstazi wrote in 2015 that regression test selection "was proposed over three decades ago". testwise is one more tool for it, not the first. Three others, each described from its own documentation (read in November 2026):

| | Open source | Build tools | How it finds what a test depends on | Runs locally | Needs a server |
|---|---|---|---|---|---|
| **testwise** | Yes (Apache 2.0) | Gradle (Kotlin and Java, JUnit 4 and 5) | Statically: reads the compiled classes of the build, class by class, and widens the pick where classes cannot show a link | Yes | No |
| **[Ekstazi](https://github.com/gliga/ekstazi)** | Yes (Apache 2.0) | Maven (JUnit 3 and 4 in its table of tested versions) | Dynamically: it "tracks dynamic dependencies of tests on files" while the tests run | Yes, in the Maven build | No server is mentioned |
| **[STARTS](https://github.com/TestingResearchIllinois/starts)** | Yes (University of Illinois/NCSA licence) | Maven ("Maven-based Java programs", Surefire 2.14 and above) | Statically, by class: "a static class-level regression test selection tool" | Yes, as a Maven plugin | No server is mentioned |
| **[Develocity Predictive Test Selection](https://docs.develocity.ai/predictive-test-selection/)** | No (a commercial extension of Develocity) | Gradle (5.4 and later) and Maven (Surefire and Failsafe 2.22.2 and later), tests on the JUnit Platform | Learned: "a machine-learning model that learns from your organization's own build history", not static analysis or coverage | In local and CI builds, but each selection asks the server | Yes: Develocity 2022.2 or later, with Build Scan data published |

Where testwise fits:

- **Local and free.** One program, no account, no server, nothing leaves the machine. The results of one checkout answer the next on the same machine.
- **Made for Gradle**, including Kotlin and builds of many modules. Ekstazi and STARTS document Maven; Develocity supports Gradle but needs its server and a history of builds (at least 14 days of changes, its documentation says) before it makes predictions.
- **No change to the build files.** testwise passes Gradle an init script on the command line.
- **It explains each pick.** `testwise why` names the changed file and the chain of classes to the test.
- **When it is unsure, it runs the test.** Develocity's documentation says plainly that predictive selection "trades testing comprehensiveness for faster feedback" and "will rarely skip a test which would have failed"; testwise skips a test only when nothing it can see links it to the change, or when a pass is stored for exactly the same code.

And where the others do more. Ekstazi watches what each test really touches while it runs, so it sees a class loaded by a library or a file read at run time, which testwise, reading classes, can only widen around (see Limits). Develocity learns from history, so it can skip a test that the change does reach when its model judges the test "unlikely to provide a useful test signal", which saves more time; testwise would run it. Ekstazi and STARTS come with published research evaluations; testwise has its own mutation checks and the measurements above, on one real build. `testwise verify` is there so you can check it on yours.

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
- The correctness check compared only the Gradle `test` tasks of the build above, not other test tasks, and did not run optional (heavy) tests. Six real changes is a small sample. testwise's own fixtures check a second test task and a tag filter for heavy tests, with the same mutation check; neither has been measured on a real build yet.
- The class graph is coarse. A change in a low module picks most tests. testwise has no method-level reach.
- A change to a file a test task declares as an input runs every test of that task, unless `[inputs]` in `testwise.toml` names the tests that read it.
- Gradle's own build cache already makes a repeated plain run of unchanged modules fast, so against a warm Gradle the saving is smaller than against a cold full run.
- A link that no compiled class shows is invisible: a project class loaded by a library or framework (the reflection rule above sees only calls in the project's own classes), a file read by a path made at run time. Use `testwise.toml`, declared task inputs, or `--all` for these.
- A test that uses reflection runs for every change in its own module and the modules below it, even when the class it loads did not change. That is the price of not missing one.
- Compiling still takes time. A fresh copy answered from the store still had to compile its classes first (119 s on the build above).
- Not built yet: the MCP server and running on another machine.
- The build above was measured on a Windows laptop.

## License

Apache License 2.0. See `LICENSE`.
