# Security policy

## Reporting a problem

Please report security problems privately, not in a public issue.

Use GitHub's private reporting: open the **Security** tab of this repository and choose **Report a vulnerability**. Only the maintainer sees the report.

Helpful things to include:

- the version of testwise (`testwise --version`) and your operating system;
- what an attacker could do, and what they need first (for example, access to your machine or a crafted project);
- the steps to reproduce it, or a small example.

You will get a reply within a week. Once a fix is ready, it is released and the report is credited to you, unless you ask not to be named.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | Yes |
| Older | No |

Fixes go into the newest release only.

## What counts

testwise runs on your own machine and works with your own Gradle build. Problems worth reporting include:

- **The background daemon.** It listens only on `127.0.0.1`, on a random port, and refuses any request without the secret token it writes to `~/.testwise/daemon.json`. A way to reach or control it from outside your machine, from another user account, or without the token is a security problem.
- **The files it reads and writes.** testwise keeps its state under `~/.testwise` and in your project. A way to make it read, write or delete files outside those places, for example through a crafted project or path, is a security problem.
- **Running commands.** testwise starts your project's own Gradle wrapper. A way to make it run a different program than the one your project names is a security problem.

Not a testwise problem: code that your own build or tests run when testwise asks Gradle to run them. A project you choose to build can always run code on your machine, with or without testwise.
