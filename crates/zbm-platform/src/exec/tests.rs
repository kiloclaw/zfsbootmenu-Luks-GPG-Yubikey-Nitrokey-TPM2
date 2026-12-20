//! Tests of running programs on the system.

use super::*;
use crate::event::CancelToken;

#[test]
fn programs_can_start_with_default_signal_actions() {
    let interrupt = 1_u64 << (Signal::Interrupt.number() - 1);
    let mask = |command: Command| {
        let output = SystemRunner
            .run(&command.args(["SigIgn", "/proc/self/status"]))
            .unwrap();
        let text = output.stdout_text();
        u64::from_str_radix(text.trim().trim_start_matches("SigIgn:").trim(), 16).unwrap()
    };
    // Children of this test may run meanwhile; ignoring SIGINT does them no harm.
    zbm_sys::ignore_signal(Signal::Interrupt).unwrap();
    let inherited = mask(Command::new("grep"));
    let restored = mask(Command::new("grep").default_signal(Signal::Interrupt));
    let merged = mask(
        Command::new("grep")
            .default_signal(Signal::Interrupt)
            .merge_stderr(),
    );
    zbm_sys::restore_default(Signal::Interrupt).unwrap();
    assert_ne!(inherited & interrupt, 0);
    assert_eq!(restored & interrupt, 0);
    assert_eq!(merged & interrupt, 0);
    assert_eq!(
        Command::new("bash")
            .default_signal(Signal::Interrupt)
            .get_default_signals(),
        [Signal::Interrupt]
    );
}

#[test]
fn captures_output_and_status() {
    let output = SystemRunner
        .run(&Command::shell("echo out; echo err >&2; exit 3").stderr(Stream::Capture))
        .unwrap();
    assert_eq!(output.stdout, b"out\n");
    assert_eq!(output.stderr, b"err\n");
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(output.status.perl_code(), 3);
    assert_eq!(output.status.shell_code(), 3);
    assert!(!output.status.is_success());
}

#[test]
fn merged_streams_keep_their_order() {
    let output = SystemRunner
        .run(
            &Command::new("sh")
                .args(["-c", "echo one; echo two >&2; echo three"])
                .merge_stderr(),
        )
        .unwrap();
    assert_eq!(output.stdout_text(), "one\ntwo\nthree\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn merged_streams_need_no_shell() {
    // No `sh` can be found on this `PATH`: the program gets the pipe itself.
    let output = SystemRunner
        .run(
            &Command::new("/bin/ls")
                .args(["/proc/self/fd/1", "/zbm-no-such-file"])
                .env("PATH", "/zbm-nowhere")
                .merge_stderr(),
        )
        .unwrap();
    let text = output.stdout_text();
    assert!(text.contains("/proc/self/fd/1"), "{text}");
    assert!(text.contains("zbm-no-such-file"), "{text}");
    assert_eq!(output.status.code(), Some(2));
    // Into nothing, and where this process's standard output goes.
    let quiet = Command::new("/bin/ls")
        .arg("/zbm-no-such-file")
        .stdout(Stream::Null)
        .merge_stderr();
    let output = SystemRunner.run(&quiet).unwrap();
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let shown = Command::new("/bin/true")
        .stdout(Stream::Inherit)
        .merge_stderr();
    assert!(SystemRunner.run(&shown).unwrap().status.is_success());
}

#[test]
fn merged_arguments_are_passed_unchanged() {
    let output = SystemRunner
        .run(
            &Command::new("printf")
                .args(["[%s]", "a b", "$HOME", "\"q\""])
                .merge_stderr(),
        )
        .unwrap();
    assert_eq!(output.stdout_text(), "[a b][$HOME][\"q\"]");
}

#[test]
fn feeds_standard_input() {
    let big = "x".repeat(1 << 20);
    let output = SystemRunner
        .run(
            &Command::new("wc")
                .arg("-c")
                .stdin(Input::Bytes(big.into_bytes())),
        )
        .unwrap();
    assert_eq!(output.stdout_text().trim(), (1 << 20).to_string());
}

#[test]
fn secrets_travel_through_pipes() {
    let output = SystemRunner
        .run(
            &Command::new("sh")
                .args(["-c", "tr a-z A-Z; echo done >&2"])
                .stdin(Input::secret(Secret::copy_from(b"hunter2")))
                .stdout(Stream::CaptureSecret)
                .stderr(Stream::Capture),
        )
        .unwrap();
    assert!(output.status.is_success());
    assert_eq!(output.secret.as_ref().unwrap().expose(), b"HUNTER2");
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"done\n");

    let missing = SystemRunner
        .run(
            &Command::new("zbm-no-such-program")
                .stdin(Input::secret(Secret::copy_from(b"x")))
                .stdout(Stream::CaptureSecret)
                .merge_stderr(),
        )
        .unwrap();
    assert_eq!(missing.status.code(), Some(127));
    assert!(missing.secret.is_some());
}

#[test]
fn standard_error_read_as_a_secret_ends_up_in_its_own_buffer() {
    let echo = |limit: usize| {
        SystemRunner.run(
            &Command::new("sh")
                .args(["-c", "cat >&2; echo out"])
                .stdin(Input::secret(Secret::copy_from(b"hunter2")))
                .stdout(Stream::Capture)
                .stderr(Stream::CaptureSecret)
                .output_limit(limit),
        )
    };
    let output = echo(100).unwrap();
    assert_eq!(output.stderr, b"hunter2");
    assert_eq!(output.stdout, b"out\n");
    assert!(output.secret.is_none());
    assert!(echo(3).is_err());
}

#[test]
#[allow(
    clippy::large_stack_arrays,
    reason = "vec! builds the input on the heap"
)]
fn input_the_command_does_not_read_is_not_an_error() {
    // More than a pipe holds, to a program that exits at once.
    let big = vec![b'x'; 1 << 20];
    let output = SystemRunner
        .run(&Command::new("true").stdin(Input::Bytes(big)))
        .unwrap();
    assert!(output.status.is_success());
    let output = SystemRunner
        .run(&Command::new("false").stdin(Input::secret(Secret::copy_from(&[0; 1 << 20]))))
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_secret_input_does_not_show_in_debug_output() {
    let command = Command::new("cryptsetup")
        .arg("open")
        .stdin(Input::secret(Secret::copy_from(b"hunter2")));
    assert!(!format!("{command:?}").contains("hunter2"));
    let output = Output::with_secret(Status::exited(0), Secret::copy_from(b"key"));
    assert!(!format!("{output:?}").contains("key\""));
    assert_eq!(output.secret.unwrap().expose(), b"key");
}

#[test]
fn missing_program_reports_127() {
    let output = SystemRunner
        .run(&Command::new("zbm-no-such-program").stderr(Stream::Capture))
        .unwrap();
    assert_eq!(output.status.code(), Some(127));
    assert_eq!(
        output.stderr_text(),
        "zbm-no-such-program: command not found\n"
    );

    let merged = SystemRunner
        .run(&Command::new("zbm-no-such-program").merge_stderr())
        .unwrap();
    assert_eq!(merged.status.code(), Some(127));
}

#[test]
fn a_missing_program_is_reported_where_standard_error_goes() {
    let missing = |stderr: Stream| {
        SystemRunner
            .run(&Command::new("zbm-no-such-program").stderr(stderr))
            .unwrap()
    };

    let secret = missing(Stream::CaptureSecret);
    let discarded = missing(Stream::Null);
    let shown = missing(Stream::Inherit);

    assert!(secret.secret.is_none());
    assert_eq!(
        secret.stderr_text(),
        "zbm-no-such-program: command not found\n"
    );
    assert_eq!(discarded.stderr_text(), "");
    assert_eq!(shown.status.code(), Some(127));
}

#[test]
fn signal_statuses_follow_perl_and_shell() {
    let output = SystemRunner.run(&Command::shell("kill -9 $$")).unwrap();
    assert_eq!(output.status.signal(), Some(9));
    assert_eq!(output.status.code(), None);
    assert_eq!(output.status.perl_code(), 0);
    assert_eq!(output.status.shell_code(), 137);
}

#[test]
fn environment_changes_apply() {
    let output = SystemRunner
        .run(
            &Command::shell("echo \"${ZBM_A:-unset} ${HOME:-unset}\"")
                .env("ZBM_A", "set")
                .env_remove("HOME"),
        )
        .unwrap();
    assert_eq!(output.stdout_text(), "set unset\n");
}

#[test]
fn display_joins_program_and_arguments() {
    let command = Command::new("zfs").args(["get", "-H", "name"]);
    assert_eq!(command.display(), "zfs get -H name");
    assert_eq!(command.program(), "zfs");
    assert_eq!(command.get_args().len(), 3);
}

#[test]
fn a_command_keeps_its_root_and_shows_as_before() {
    let plain = Command::new("sh").args(["-c", "exit 0"]);
    assert_eq!(plain.get_root(), None);
    let rooted = plain.clone().root("/zfsbootmenu/mnt");
    assert_eq!(rooted.get_root(), Some(Path::new("/zfsbootmenu/mnt")));
    assert_eq!(rooted.display(), plain.display());
    assert_ne!(rooted, plain);

    let error = SystemRunner
        .run(&Command::new("true").root("/a\0b"))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
}

#[test]
fn a_command_keeps_its_namespace_capabilities_and_death_signal() {
    let plain = Command::new("sh");
    assert_eq!(plain.get_pid_namespace(), None);
    assert_eq!(plain.get_drop_capabilities(), 0);
    assert_eq!(plain.get_parent_death_signal(), None);
    // Nothing given up is nothing set.
    assert_eq!(plain.clone().drop_capabilities(0), plain);
    let (reader, _writer) = io::pipe().unwrap();
    let space = crate::process::PidSpace::from(std::os::fd::OwnedFd::from(reader));
    let set = plain
        .clone()
        .pid_namespace(space.clone())
        .drop_capabilities(1 << 21)
        .drop_capabilities(1 << 2)
        .parent_death_signal(Signal::Kill);
    assert_eq!(set.get_pid_namespace(), Some(&space));
    assert_eq!(set.get_drop_capabilities(), (1 << 21) | (1 << 2));
    assert_eq!(set.get_parent_death_signal(), Some(Signal::Kill));
    assert_eq!(set.display(), plain.display());
    assert_ne!(set, plain);
}

#[test]
fn a_command_gives_up_the_capabilities_it_is_told_to() {
    let mask = |command: Command, key: &str| {
        let output = SystemRunner.run(&command.args([key, "/proc/self/status"]))?;
        let text = output.stdout_text();
        Ok::<u64, io::Error>(
            u64::from_str_radix(text.trim().trim_start_matches(key).trim(), 16).unwrap(),
        )
    };
    let own = mask(Command::new("grep"), "CapEff:").unwrap();
    let admin = 1 << 21;
    let dropped = mask(Command::new("grep").drop_capabilities(admin), "CapBnd:");
    // `CAP_SETPCAP`, which dropping from the bounding set needs.
    if own & (1 << 8) == 0 {
        assert_eq!(dropped.unwrap_err().raw_os_error(), Some(1)); // EPERM
    } else {
        assert_eq!(dropped.unwrap() & admin, 0);
    }
}

#[test]
fn a_command_with_a_root_runs_in_that_root_s_top_directory() {
    match SystemRunner.run(&Command::new("pwd").root("/")) {
        Ok(output) => assert_eq!(output.stdout_text(), "/\n"),
        // A user may not change roots.
        Err(error) => assert_eq!(error.raw_os_error(), Some(1), "{error}"),
    }
    // A program missing in a root that exists is not found there.
    let missing = Command::new("zbm-no-such-program")
        .root("/")
        .stderr(Stream::Capture);
    match SystemRunner.run(&missing) {
        Ok(output) => {
            assert_eq!(output.status.code(), Some(127));
            let message = "zbm-no-such-program: command not found\n";
            assert_eq!(output.stderr_text(), message);
        }
        Err(error) => assert_eq!(error.raw_os_error(), Some(1), "{error}"),
    }
}

#[test]
fn a_root_that_cannot_be_entered_is_named_and_not_the_program() {
    // The same for a user: the root is looked up before the right to
    // change roots is checked.
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    for (root, kind, reason) in [
        (
            "/nonexistent/zbm-root",
            io::ErrorKind::NotFound,
            "No such file or directory (os error 2)",
        ),
        (file, io::ErrorKind::NotADirectory, "not a directory"),
    ] {
        let command = Command::new("true").root(root).stderr(Stream::Capture);
        let error = SystemRunner.run(&command).unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        let message = format!("cannot change root directory to {root}: {reason}");
        assert_eq!(error.to_string(), message);
    }
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test measures that the program was stopped in real time"
)]
fn a_program_past_its_time_is_killed() {
    let started = std::time::Instant::now();
    let output = SystemRunner
        .run(
            &Command::new("sleep")
                .arg("30")
                .timeout(Duration::from_millis(100)),
        )
        .unwrap();

    assert_eq!(output.status.signal(), Some(Signal::Kill.number()));
    assert!(started.elapsed() < Duration::from_secs(10));

    let quick = SystemRunner
        .run(&Command::shell("echo done").timeout(Duration::from_secs(30)))
        .unwrap();
    assert_eq!(quick.stdout_text(), "done\n");
    assert!(quick.status.is_success());
    let limited = Command::new("x")
        .timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(9));
    assert_eq!(limited.get_timeout(), Some(Duration::from_secs(5)));
    assert_eq!(Command::new("x").get_timeout(), None);
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test measures that the program was stopped in real time"
)]
fn a_program_is_killed_on_time_while_its_output_stays_open() {
    let started = std::time::Instant::now();
    // What it printed before is kept; a child left holding the pipe does
    // not keep the runner reading.
    let output = SystemRunner
        .run(
            &Command::shell("echo started; sleep 30 & sleep 30")
                .timeout(Duration::from_millis(200)),
        )
        .unwrap();
    assert_eq!(output.stdout_text(), "started\n");
    assert_eq!(output.status.signal(), Some(Signal::Kill.number()));
    // One that closed its output is killed on time too.
    let closed = SystemRunner
        .run(&Command::shell("exec >&-; sleep 30").timeout(Duration::from_millis(100)))
        .unwrap();
    assert_eq!(closed.status.signal(), Some(Signal::Kill.number()));
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test measures that the program was stopped in real time"
)]
fn a_cancelled_program_is_killed() {
    let started = std::time::Instant::now();
    let token = CancelToken::new().unwrap();
    let canceller = token.clone();
    let cancel = crate::event::spawn_traced("canceller", move || {
        std::thread::sleep(Duration::from_millis(100));
        canceller.cancel();
    })
    .unwrap();
    let output = SystemRunner
        .run(&Command::shell("echo started; sleep 30").cancel(&token))
        .unwrap();
    cancel.join().unwrap();
    assert_eq!(output.stdout_text(), "started\n");
    assert_eq!(output.status.signal(), Some(Signal::Kill.number()));

    // Cancelled already: it is killed at once, also without output to read.
    let quiet = SystemRunner
        .run(
            &Command::new("sleep")
                .arg("30")
                .stdout(Stream::Null)
                .cancel(&token),
        )
        .unwrap();
    assert_eq!(quiet.status.signal(), Some(Signal::Kill.number()));
    assert!(started.elapsed() < Duration::from_secs(10));

    // A token that is not cancelled lets the program finish.
    let left = CancelToken::new().unwrap();
    let done = SystemRunner
        .run(&Command::shell("echo done").cancel(&left))
        .unwrap();
    assert!(done.status.is_success() && done.stdout_text() == "done\n");
    assert_eq!(Command::new("x").cancel(&left).get_cancel(), Some(&left));
    assert_eq!(Command::new("x").get_cancel(), None);
}

#[test]
fn output_past_its_limit_is_an_error_and_ends_the_program() {
    // `yes` writes for ever: past the limit its pipe is closed, and it ends.
    let flood = Command::new("yes").output_limit(1000);
    let error = SystemRunner.run(&flood).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("1000 bytes"), "{error}");
    let secret = Command::new("yes")
        .stdout(Stream::CaptureSecret)
        .output_limit(10);
    assert!(SystemRunner.run(&secret).is_err());
    let noisy = Command::new("sh")
        .args(["-c", "yes >&2"])
        .stderr(Stream::Capture)
        .output_limit(10);
    assert!(SystemRunner.run(&noisy).is_err());
    // Up to the limit, everything is taken.
    let exact = Command::new("printf").arg("0123456789").output_limit(10);
    assert_eq!(SystemRunner.run(&exact).unwrap().stdout, b"0123456789");
    assert_eq!(
        Command::new("x").get_output_limit(Stream::Capture),
        OUTPUT_LIMIT
    );
    assert_eq!(
        Command::new("x").get_output_limit(Stream::CaptureSecret),
        SECRET_LIMIT
    );
}

/// A terminal of pipes: what a program reads, and what it writes.
fn pipe_terminal(typed: &[u8]) -> (TerminalRunner, io::PipeReader) {
    let (input, mut keys) = io::pipe().unwrap();
    let (screen, output) = io::pipe().unwrap();
    std::io::Write::write_all(&mut keys, typed).unwrap();
    drop(keys);
    (TerminalRunner::new(input.into(), output.into()), screen)
}

/// What `runner`'s programs wrote, once it is dropped.
fn written(runner: TerminalRunner, mut screen: io::PipeReader) -> String {
    drop(runner);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut screen, &mut text).unwrap();
    text
}

#[test]
fn programs_on_a_terminal_read_and_write_it_in_a_session_of_their_own() {
    let (runner, screen) = pipe_terminal(b"typed\n");
    let script = "read line; echo \"got $line\"; echo err >&2; \
                  [ \"$(ps -o sid= -p $$)\" -eq $$ ] && echo leader; \
                  (exec 3</dev/tty) 2>/dev/null || echo no tty";
    let output = runner
        .run(&Command::shell(script).stdout(Stream::Inherit))
        .unwrap();
    assert!(output.status.is_success());
    // Captured streams are captured, as on any runner.
    let captured = runner.run(&Command::shell("echo kept")).unwrap();
    assert_eq!(captured.stdout, b"kept\n");
    let merged = runner
        .run(
            &Command::shell("echo both >&2")
                .stdout(Stream::Inherit)
                .merge_stderr(),
        )
        .unwrap();
    assert!(merged.status.is_success());
    let missing = runner
        .run(&Command::new("zbm-no-such-program").stdout(Stream::Inherit))
        .unwrap();
    assert_eq!(missing.status.code(), Some(127));

    let text = written(runner, screen);
    assert!(text.contains("got typed\n"), "{text}");
    assert!(text.contains("err\n"), "{text}");
    assert!(text.contains("leader\n"), "{text}");
    // No controlling terminal: opening `/dev/tty` fails.
    assert!(text.contains("no tty\n"), "{text}");
    assert!(text.contains("both\n"), "{text}");
    assert!(!text.contains("kept"), "{text}");
    assert!(
        text.contains("zbm-no-such-program: command not found"),
        "{text}"
    );
}
