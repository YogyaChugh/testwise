//! testwise: runs only the tests your changes can affect, and tells you the result in a few lines.

use clap::{Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;
use testwise::home::Home;
use testwise::protocol::Request;
use testwise::{client, daemon, engine, queue, util};

#[derive(Parser)]
#[command(name = "testwise", version, about = "Runs only the tests your changes can affect, and tells you the result in a few lines.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Print the answer as JSON, for programs.
    #[arg(long, global = true)]
    json: bool,
    /// Do the work in this process instead of the background daemon.
    #[arg(long, global = true)]
    no_daemon: bool,
    /// Give Gradle a project property (-Pname or -Pname=value), as a test task may need to run its optional tests.
    #[arg(short = 'P', long = "property", global = true, value_name = "NAME[=VALUE]")]
    properties: Vec<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the tests your changes can affect, and say how it went.
    Test {
        /// Treat these files as the changes, instead of comparing with the last run.
        paths: Vec<String>,
        /// Take the changes from `git diff` against this ref.
        #[arg(long)]
        since: Option<String>,
        /// Run every test.
        #[arg(long)]
        all: bool,
    },
    /// Show which tests would run, and run nothing.
    Affected {
        paths: Vec<String>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        all: bool,
    },
    /// Check the picks against a full run: run every test, and report each test whose result changed although it was not picked.
    /// The change is the one since the last full run, unless paths or --since name it. The exit code is 1 when a test was missed.
    Verify {
        /// Treat these files as the changes.
        paths: Vec<String>,
        /// Take the changes from `git diff` against this ref.
        #[arg(long)]
        since: Option<String>,
    },
    /// Why a test was picked. Give a name or an id like t3.
    Why { test: String },
    /// The message and the stack of one test, with the first lines of its output. Example: show r1 t3
    Show { run: String, test: String },
    /// A slice of one test's output.
    Log {
        run: String,
        test: String,
        /// Only these lines, for example 40-80.
        #[arg(long)]
        lines: Option<String>,
        /// Only lines that contain this text.
        #[arg(long)]
        grep: Option<String>,
    },
    /// The queue, free memory and the size of the result store.
    Status,
    /// Tests that passed only on retry, and how often.
    Flaky,
    /// Stop the background daemon.
    Stop,
    /// Run the daemon in the foreground. testwise starts it by itself; you rarely need this.
    #[command(hide = true)]
    Daemon,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    util::stop_leaking_standard_handles();
    let home = Home::from_environment();
    let request = match &cli.command {
        Command::Daemon => {
            return match daemon::serve(home) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("{message}");
                    ExitCode::FAILURE
                }
            };
        }
        Command::Stop => {
            println!("{}", if client::stop(&home) { "stopped the daemon" } else { "no daemon was running" });
            return ExitCode::SUCCESS;
        }
        Command::Test { paths, since, all } => request("test", paths.clone(), since.clone(), *all, None, None, &cli.properties),
        Command::Affected { paths, since, all } => request("affected", paths.clone(), since.clone(), *all, None, None, &cli.properties),
        Command::Verify { paths, since } => request("verify", paths.clone(), since.clone(), false, None, None, &cli.properties),
        Command::Why { test } => request("why", vec![test.clone()], None, false, None, None, &cli.properties),
        Command::Show { run, test } => request("show", vec![run.clone(), test.clone()], None, false, None, None, &cli.properties),
        Command::Log { run, test, lines, grep } => request("log", vec![run.clone(), test.clone()], None, false, lines.clone(), grep.clone(), &cli.properties),
        Command::Status => request("status", Vec::new(), None, false, None, None, &cli.properties),
        Command::Flaky => request("flaky", Vec::new(), None, false, None, None, &cli.properties),
    };
    let answer = if cli.no_daemon {
        Ok(engine::Engine::new(home, Arc::new(queue::DirectScheduler)).handle(&request))
    } else {
        client::send(&home, &request)
    };
    match answer {
        Ok(answer) => {
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&answer.data).unwrap_or_default());
            } else {
                print!("{}", answer.text);
            }
            if answer.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            eprintln!("testwise could not do that: {message}");
            ExitCode::FAILURE
        }
    }
}

fn request(command: &str, args: Vec<String>, since: Option<String>, all: bool, lines: Option<String>, grep: Option<String>, properties: &[String]) -> Request {
    let cwd = util::slashed(&std::env::current_dir().unwrap_or_default());
    Request { command: command.to_string(), cwd, args, since, all, lines, grep, properties: properties.to_vec() }
}
