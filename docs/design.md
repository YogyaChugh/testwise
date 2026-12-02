# testwise: design

This is the working design. The README is for people who use testwise; this page is for people who build it.

## What it does

You change some files. testwise works out which tests those changes can affect, runs only those, and tells you the result in a few lines. If you want more (the stack trace, the output of one test, why a test was picked), you ask for it.

It is built for two kinds of users at once:

- **people**, who want a fast answer after an edit;
- **coding agents**, which run tests many times an hour, pay for every line they read, and often work in several copies of the same repository at the same time.

The first version supports Gradle projects on the JVM (Kotlin and Java, JUnit 4 and 5). The core does not depend on Gradle: a project type is an adapter, so others (Maven, pytest, Jest) can come later.

## The promises

1. **Never a wrong green.** If testwise is not sure a test is unaffected, it runs it. Every shortcut has a fallback that runs more, not less.
2. **The same code gives the same answer, once.** A result is stored under a fingerprint of everything the test touches. Ask again with the same code, from any folder on the machine, and you get the stored answer.
3. **Short by default.** The first answer fits in about fifteen lines. Details come only when asked, in slices.
4. **A machine stays usable.** All requests go through one queue that knows how much memory is free.
5. **Nothing leaves the machine** unless you point testwise at another machine of yours. No telemetry, no accounts, no cloud.

## The parts

```
  CLI (testwise ...)  ─┐
  MCP server (stdio)  ─┼──> daemon (one per machine) ──> adapter (Gradle) ──> gradle / gradlew
  HTTP (other hosts)  ─┘        │
                                ├── project model     (modules, source sets, outputs, dependencies)
                                ├── dependency index  (which classes and files each test reaches)
                                ├── result store      (fingerprint -> result)
                                ├── queue             (memory-aware, de-duplicating)
                                └── run history       (for drill-down and flaky detection)
```

- **Daemon.** Starts on first use, stays up, stops after an idle time (default 30 minutes). Listens on a local port with a random token written to `~/.testwise/daemon.json`. Written in Rust: one small binary, starts in milliseconds, and the daemon itself uses a few tens of MB, so it fits an 8 GB laptop next to the builds it runs.
- **CLI.** A thin client. Starts the daemon if needed.
- **MCP server.** A thin stdio adapter over the same calls, for agents that speak MCP. Hand-written JSON-RPC, no SDK dependency.
- **HTTP.** The same calls over the network, off by default, for using another machine as the runner or sharing its result store.

## Picking the tests

### Project model

Read through a small Gradle init script that testwise passes on the command line (nothing is added to the user's build). It reports, per project: its source sets with their source and resource folders and class output folders, its project dependencies (named by any configuration, so a module used only as an annotation processor counts), the test tasks and their configured inputs. Cached; read again when a build file changes.

### Dependency index

Built from the compiled classes, not the source:

- For every class in every main and test output folder, read its constant pool (testwise's own class-file reader; the format is small and stable) and collect the classes it refers to.
- Map each class to its source file (the `SourceFile` attribute plus the package path; Kotlin file facades and nested classes included).
- For every test class: the set of project classes it can reach, followed transitively across modules.

Updated incrementally after each build: only changed class files are read again.

### From changed files to tests

| Changed file | What runs |
|---|---|
| A source file of a main source set | Tests whose reach includes any class compiled from it |
| A test source file | That test class, and tests that reach classes in it (test helpers) |
| A resource file of a source set | All tests of modules that depend on that module |
| A file a test task declares as an input (a file, or anything inside a folder it declares, in any module) | All tests of that task, or only the tests `testwise.toml` names as reading it (`[inputs]`) |
| A build file, `gradle.properties`, a version catalog, the wrapper | Everything (the model may have changed) |
| Anything else inside a module | All tests of that module |
| Anything outside every module | Everything |

### The holes in bytecode, and how they are closed

Bytecode does not show every dependency. Each gap widens the selection instead of risking a miss:

- **Inlined constants** (Java `static final` primitives and strings, Kotlin `const val`) **and Kotlin `inline` functions**: the code that uses one holds a copy and does not name where it came from. It is compiled again when the value changes, so its bytecode changes, and a test behaves by the bytecode it loads. The hash of every class is saved with each snapshot of the files; selection picks the tests that reach a class whose bytecode differs from that record, whatever its source, with the reason "X was compiled again with new bytecode". A changed file that declares a constant or an inline function then needs nothing more. Without the record (the first run after an upgrade, or changes named by paths or `--since`, which are not measured against it), such a file picks every test of every module that depends on its module, and the reason names what it declares. Inline functions are found by a scan of the source with comments and string literals left out (if the file cannot be read as Kotlin, the whole text is scanned); a caller that inlined one also carries `$i$f$<name>` markers in its local variable table, which the index reads as an extra edge.
- **Class names in strings** (`Class.forName("a.B")`): text shaped like a class name in the constant pool is read as a reference.
- **Reflection and dynamic loading**: the class-file reader records calls (method references in the constant pool, not mere mentions) to `Class.forName`, `loadClass(String...)`, `ServiceLoader`, `MethodHandles.lookup`/`publicLookup`/`privateLookupIn` and the `find*`/`unreflect*` methods of `MethodHandles.Lookup`, `Proxy.newProxyInstance`/`getProxyClass`, and anything in `kotlin/reflect/full/`. A test that reaches a class making such a call is treated as reaching every class of its own module and every main class of the modules it depends on: selection picks it for a change to any of them, and its fingerprint holds all of them. A lambda or a string concatenation names `MethodHandles$Lookup` only in its bootstrap method and does not count.
- **Classes loaded by code outside the project, resources read by a path made at run time**: not visible. Covered by the resource rule, by declared task inputs, and by a full run (see below). A project can also list extra edges in `testwise.toml` (`"src/foo/Plugin.kt" = ["FooTest"]`).
- **Something the index has never seen** (first run, a class that failed to compile): falls back to module level.

### The safety net

testwise is honest about what it skipped. Every answer says how many tests were skipped as unaffected and how many were served from the store. `testwise test --all` runs everything; a configurable schedule (for example "every 20 runs" or "nightly") does it automatically and reports any test that fails in a full run but was skipped by selection. That is a selection bug, and it is shown loudly.

## Remembering results

The fingerprint of a test class is a hash of:

- its own class bytes,
- the bytes of every class it reaches,
- the resource files of the modules it reaches, as written and as processed by `processResources`,
- the inputs its test task declares (less what `testwise.toml` says only other tests read),
- the JDK version, the test task's JVM arguments (those of argument providers too), system properties, the environment variables the build sets, its working folder, its name filters, and the test framework version,
- the framework's filters, a JUnit tag filter by its effect on this class: the class's tags (its own, its methods', its superclasses', its interfaces', its nested classes', and those of project annotations that carry `@Tag`) decide which tag names count. Where a library annotation could carry a tag, the whole filter counts,
- the contents (sha256) of every file on the test task's classpath that the build does not make itself, under its file name. The project's own jars are left out: their classes are already counted, and they may not be built yet. A hash is remembered by path, size and modification time (`~/.testwise/file-hashes.json`), and a file changed in the last few seconds is read again next time, since its time may not have moved.

The Gradle properties of a request (`-P`) are not in the fingerprint as such: the model is read with them, and what they change for a test is in the parts above. Folders are digested once per call, and a file's hash is remembered by path, size and time, so a call with little changed reads little.

Passed results are stored. Failed results are stored too but always marked, and a failed test is retried once automatically: if it passes the second time it is reported as **flaky**, not as passed, and remembered as flaky.

The store lives in `~/.testwise/store/`, shared by every checkout on the machine. Two folders with the same code ask for the same fingerprints, so the second one gets its answer instantly.

## The queue

- One queue per machine. A request names its folder, its selection and its fingerprints.
- **De-duplication:** if a request asks for a fingerprint that is already being run, it waits for that run instead of starting a second.
- **Superseding:** a newer request from the same folder replaces an older one that has not started.
- **Memory slots:** a run starts only when free memory is above a threshold (default 3 GB) and fewer than N runs are going (default: one per 4 GB of RAM). Both are configurable.
- Gradle is run through the project's own wrapper (`gradlew`), which keeps its warm Gradle daemon per folder; testwise passes a filter of the picked classes (in a file the init script reads) and reads the JUnit XML reports. A task all of whose classes are picked runs with no filter. A class a filter of the build leaves out entirely has no report; it counts as skipped only when Gradle's output shows the task ran and passed.

## Answers, for people and for agents

Every command has a short default and asks for more by name. Ids are stable, so an agent can drill down without re-running anything.

```
$ testwise test
3 changed files -> 41 tests picked (1,212 skipped as unaffected, 37 served from store)
ran 4 test classes in 18 s: 39 passed, 1 failed, 1 flaky

FAILED  OrderTotalTest > appliesDiscountOnce   expected:<90> but was:<81>   (run r17, t3)
FLAKY   CacheTest > evictsOldest               passed on retry               (run r17, t9)

more: testwise show r17 t3 | testwise why t3 | testwise log r17 t3
```

| Command | Gives |
|---|---|
| `testwise test [paths...] [--since <git ref>] [--all]` | The summary above. By default the changes are the working tree against the last run's state |
| `testwise affected [paths...]` | What would run, and nothing is run |
| `testwise why <test>` | The changed file and the chain of classes that made this test run |
| `testwise show <run> <test>` | The message and the stack, trimmed to the project's own frames, with the first lines of its output |
| `testwise log <run> <test> [--lines 40-80] [--grep text]` | A slice of the test's output |
| `testwise status` | Queue, running jobs, free memory, store size |
| `testwise flaky` | Tests seen flaky, with how often |

Every command also takes `--json`. The MCP server offers the same calls as tools; each has a `detail` argument (`summary`, `failures`, `full`) with `summary` as the default.

## Using another machine

A second machine (a small laptop, a server) can run the daemon with HTTP on. The client then:

- sends the work: the commit and the uncommitted changes as a git bundle and a patch, so the remote side needs only a clone of the repository;
- or only asks the remote's result store, so a test the remote already ran is not run here.

Off by default, token-protected, meant for machines you own on your own network.

## Building testwise

- Rust, built with Cargo, one static binary per platform (Windows, macOS, Linux). Dependencies kept small and well known (for example `serde`/`serde_json` for JSON, `sha2` for fingerprints, `clap` for the command line, a small HTTP server crate); each one is named with its reason in `Cargo.toml`. The class-file reader is testwise's own. Java is needed only because the projects it tests need it.
- Tests run against small fixture projects under `src/test/fixtures/` (a three-module Gradle build with Kotlin and Java, inline functions, constants, resources and a reflective test). The key test is a **mutation check**: for each production file of a fixture, introduce a breaking change, run every test, and assert that every test that fails was picked by selection.
- No telemetry, no network calls except Gradle's own dependency downloads and the HTTP mode when the user turns it on.

## Milestones

1. **Local selection and runs:** project model, dependency index, selection, running picked tests through the project's Gradle wrapper, `test`, `affected`, `why`, `show`, `log`. The mutation check passes on the fixtures.
2. **Result store and queue:** fingerprints, store, flaky retry, the daemon with de-duplication, superseding and memory slots, `status`, `flaky`.
3. **MCP server.**
4. **Another machine:** HTTP mode, sending work, the shared store.
5. **For people:** README, examples, `CONTRIBUTING.md`, a CI workflow file (kept local until the repository is published).
