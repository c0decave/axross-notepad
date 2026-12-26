//! The helper as a process: a mismatching build says so and exits, end of input ends it at once,
//! and a lying frame length does not make it allocate.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn spawn() -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_axn-highlight-helper"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 1) as u32).to_le_bytes().to_vec();
    v.push(tag);
    v.extend_from_slice(body);
    v
}

fn wait(mut c: std::process::Child, max: Duration) -> Option<std::process::ExitStatus> {
    let t = Instant::now();
    while t.elapsed() < max {
        if let Some(s) = c.try_wait().unwrap() {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = c.kill();
    let _ = c.wait();
    None
}

#[test]
fn a_helper_of_another_build_exits_with_the_version_status() {
    let mut c = spawn();
    let mut i = c.stdin.take().unwrap();
    i.write_all(&frame(9, b"0.0.0:deadbeef")).unwrap();
    i.flush().unwrap();
    let s = wait(c, Duration::from_secs(5)).expect("it ends");
    assert_eq!(s.code(), Some(3));
}

#[test]
fn end_of_input_ends_the_helper_at_once() {
    let mut c = spawn();
    drop(c.stdin.take());
    let s = wait(c, Duration::from_secs(2)).expect("it ends within 2 s");
    assert_eq!(s.code(), Some(0));
}

#[test]
fn a_lying_frame_length_ends_it_without_allocating() {
    let mut c = spawn();
    let mut i = c.stdin.take().unwrap();
    // a 900 MB frame that never comes, then the pipe closes
    i.write_all(&(900u32 << 20).to_le_bytes()).unwrap();
    i.write_all(&[1, 2, 3]).unwrap();
    drop(i);
    assert!(wait(c, Duration::from_secs(3)).is_some());
}
