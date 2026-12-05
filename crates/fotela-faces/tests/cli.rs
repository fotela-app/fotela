//! The built `fotela-faces` program, run as fotela runs it, without models:
//! what it says about its arguments, its input and missing model files. The
//! models themselves are exercised by `fotela-media`'s face tests.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fotela-faces"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The program may exit before it reads everything.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A grey 4 x 4 PPM.
fn picture() -> Vec<u8> {
    let mut ppm = b"P6\n4 4\n255\n".to_vec();
    ppm.extend([128u8; 48]);
    ppm
}

fn detect(models: &Path, model: &str) -> Output {
    run(
        &["detect", "--models", models.to_str().unwrap(), "--model", model],
        &picture(),
    )
}

#[test]
fn the_version_is_printed_and_anything_unknown_is_a_usage_error() {
    let version = run(&["--version"], b"");
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("fotela-faces "));
    for args in [
        &[][..],
        &["detect"],
        &["detect", "--models", "/m", "--model", "arcface"],
        &["develop"],
    ] {
        let output = run(args, b"");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(said(&output).starts_with("usage: fotela-faces detect"), "{args:?}");
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn a_missing_detector_is_named_in_one_line_and_nothing_is_written() {
    let empty = tempfile::tempdir().unwrap();
    let output = detect(empty.path(), "sface");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let line = said(&output);
    assert_eq!(line.trim_end().lines().count(), 1, "{line}");
    assert!(line.starts_with("fotela-faces: cannot read the model "), "{line}");
    assert!(line.contains("face_detection_yunet_2026may.onnx"), "{line}");
}

#[test]
fn a_missing_edgeface_file_fails_only_a_request_for_edgeface() {
    // Stand-in files: enough to show which files each request opens.
    let models = tempfile::tempdir().unwrap();
    for name in ["face_detection_yunet_2026may.onnx", "face_recognition_sface_2021dec.onnx"] {
        std::fs::write(models.path().join(name), b"not a model").unwrap();
    }
    let edgeface = detect(models.path(), "edgeface");
    assert_eq!(edgeface.status.code(), Some(1));
    assert!(said(&edgeface).contains("edgeface_base.onnx"), "{}", said(&edgeface));
    // SFace's request gets as far as running the detector.
    let sface = detect(models.path(), "sface");
    assert_eq!(sface.status.code(), Some(1));
    assert!(said(&sface).contains("the face detector failed"), "{}", said(&sface));
    assert!(!said(&sface).contains("edgeface"), "{}", said(&sface));
}

#[test]
fn input_that_is_not_an_8_bit_ppm_is_refused_before_any_model_is_read() {
    let empty = tempfile::tempdir().unwrap();
    for input in [&b"\xff\xd8\xff\xe0 a JPEG"[..], b"P6\n4 4\n255\n\x80", b""] {
        let output = run(
            &["detect", "--models", empty.path().to_str().unwrap(), "--model", "sface"],
            input,
        );
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(!said(&output).contains("model"), "{}", said(&output));
    }
}
