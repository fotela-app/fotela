use super::*;
use serde::de::DeserializeOwned;

/// The value has exactly this line, and the line reads back as the value.
#[track_caller]
fn line<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: T, line: &str) {
    assert_eq!(serde_json::to_string(&value).unwrap(), line);
    assert_eq!(serde_json::from_str::<T>(line).unwrap(), value);
}

fn job() -> Job {
    Job {
        mime: "image/jpeg".into(),
        orientation: Some(6),
        size: Some([4032, 3024]),
        bytes: 5,
        hash: "ab".repeat(32),
        want: Want {
            thumbnails: Some(Thumbnails {
                version: 3,
                edges: vec![256, 1440],
            }),
            faces: Some("sface-d7911c85".into()),
            vector: Some(Vector {
                identity: "eg2-1a2b3c4d".into(),
                pixels: 1,
            }),
        },
    }
}

#[test]
fn what_fotela_sends_has_these_lines() {
    line(
        ToWorker::Hello(Hello {
            protocol: 1,
            credential: Credential::Token {
                token: "00112233445566778899aabbccddeeff".into(),
            },
        }),
        r#"{"message":"hello","protocol":1,"credential":{"kind":"token","token":"00112233445566778899aabbccddeeff"}}"#,
    );
    let hash = "ab".repeat(32);
    line(
        ToWorker::Job(job()),
        &format!(
            r#"{{"message":"job","mime":"image/jpeg","orientation":6,"size":[4032,3024],"bytes":5,"hash":"{hash}","want":{{"thumbnails":{{"version":3,"edges":[256,1440]}},"faces":"sface-d7911c85","vector":{{"identity":"eg2-1a2b3c4d","pixels":1}}}}}}"#
        ),
    );
    let small = Job {
        orientation: None,
        size: None,
        want: Want {
            faces: Some("sface-d7911c85".into()),
            ..Default::default()
        },
        ..job()
    };
    line(
        ToWorker::Job(small),
        &format!(r#"{{"message":"job","mime":"image/jpeg","bytes":5,"hash":"{hash}","want":{{"faces":"sface-d7911c85"}}}}"#),
    );
}

#[test]
fn what_a_worker_sends_has_these_lines() {
    line(
        FromWorker::Welcome(Welcome {
            protocol: 1,
            worker: "0.2.0".into(),
            can: Can {
                types: vec!["image/jpeg".into(), "image/heic".into()],
                max_bytes: 1 << 30,
                thumbnails: 3,
                pixels: 1,
                faces: vec!["sface-d7911c85".into()],
                search: vec![Pack {
                    id: "eg2".into(),
                    dim: 768,
                    identity: "eg2-1a2b3c4d".into(),
                    previous: vec!["eg2-00000000".into()],
                }],
            },
        }),
        r#"{"message":"welcome","protocol":1,"worker":"0.2.0","can":{"types":["image/jpeg","image/heic"],"max_bytes":1073741824,"thumbnails":3,"pixels":1,"faces":["sface-d7911c85"],"search":[{"id":"eg2","dim":768,"identity":"eg2-1a2b3c4d","previous":["eg2-00000000"]}]}}"#,
    );
    let made = |result| FromWorker::Made { result, bytes: 9 };
    let thumbnail = |provisional| Made::Thumbnail {
        edge: 256,
        version: 3,
        provisional,
    };
    line(
        made(thumbnail(false)),
        r#"{"message":"made","result":{"kind":"thumbnail","edge":256,"version":3},"bytes":9}"#,
    );
    line(
        made(thumbnail(true)),
        r#"{"message":"made","result":{"kind":"thumbnail","edge":256,"version":3,"provisional":true},"bytes":9}"#,
    );
    line(
        made(Made::Faces {
            version: "sface-d7911c85".into(),
        }),
        r#"{"message":"made","result":{"kind":"faces","version":"sface-d7911c85"},"bytes":9}"#,
    );
    line(
        made(Made::Vector {
            identity: "eg2-1a2b3c4d".into(),
            pixels: 1,
        }),
        r#"{"message":"made","result":{"kind":"vector","identity":"eg2-1a2b3c4d","pixels":1},"bytes":9}"#,
    );
    line(
        FromWorker::NotMade {
            what: What::Thumbnail { edge: 1440 },
            code: Code::Undecodable,
        },
        r#"{"message":"not_made","what":{"kind":"thumbnail","edge":1440},"code":"undecodable"}"#,
    );
    line(
        FromWorker::NotMade {
            what: What::Faces,
            code: Code::Failed,
        },
        r#"{"message":"not_made","what":{"kind":"faces"},"code":"failed"}"#,
    );
    line(FromWorker::Done { leave: false }, r#"{"message":"done"}"#);
    line(FromWorker::Done { leave: true }, r#"{"message":"done","leave":true}"#);
    line(
        FromWorker::Error {
            code: Code::Busy,
            seconds: Some(10),
        },
        r#"{"message":"error","code":"busy","seconds":10}"#,
    );
    line(
        FromWorker::Error {
            code: Code::WrongHash,
            seconds: None,
        },
        r#"{"message":"error","code":"wrong_hash"}"#,
    );
}

#[test]
fn a_later_field_or_code_is_passed_over_and_a_later_message_credential_or_result_is_refused() {
    assert_eq!(
        serde_json::from_str::<FromWorker>(r#"{"message":"done","later":{"a":1}}"#).unwrap(),
        FromWorker::Done { leave: false }
    );
    assert_eq!(
        serde_json::from_str::<FromWorker>(r#"{"message":"error","code":"later"}"#).unwrap(),
        FromWorker::Error {
            code: Code::Failed,
            seconds: None
        }
    );
    for code in Code::ALL {
        assert_eq!(Code::from(code.as_str().to_owned()), code);
    }
    assert!(serde_json::from_str::<FromWorker>(r#"{"message":"later"}"#).is_err());
    let grant = r#"{"message":"hello","protocol":1,"credential":{"kind":"later","token":"x"}}"#;
    assert!(serde_json::from_str::<ToWorker>(grant).is_err());
    let result = r#"{"message":"made","result":{"kind":"later"},"bytes":9}"#;
    assert!(serde_json::from_str::<FromWorker>(result).is_err());
}

#[test]
fn a_token_is_not_in_what_a_program_prints_of_a_message() {
    let hello = ToWorker::Hello(Hello {
        protocol: 1,
        credential: Credential::Token {
            token: "marked-token".into(),
        },
    });
    assert!(!format!("{hello:?}").contains("marked"));
}

#[test]
fn a_job_outside_the_limits_is_refused_before_its_bytes_are_read() {
    assert_eq!(job().check(), Ok(()));
    type Change = fn(&mut Job);
    let refused: [(&str, Change); 12] = [
        ("nothing wanted", |j| j.want = Want::default()),
        ("no thumbnail in the list", |j| {
            j.want = Want {
                thumbnails: Some(Thumbnails {
                    version: 3,
                    edges: vec![],
                }),
                ..Default::default()
            }
        }),
        ("no bytes", |j| j.bytes = 0),
        ("a short hash", |j| j.hash.truncate(63)),
        ("a hash in capitals", |j| j.hash = "AB".repeat(32)),
        ("orientation 9", |j| j.orientation = Some(9)),
        ("a type with a line break", |j| j.mime = "image/jpeg\n".into()),
        ("a thumbnail of no size", |j| j.want.thumbnails.as_mut().unwrap().edges[0] = 0),
        ("a huge thumbnail", |j| {
            j.want.thumbnails.as_mut().unwrap().edges[0] = MAX_EDGE + 1
        }),
        ("one thumbnail twice", |j| j.want.thumbnails.as_mut().unwrap().edges[0] = 1440),
        ("many thumbnails", |j| {
            j.want.thumbnails.as_mut().unwrap().edges = vec![1, 2, 3, 4, 5]
        }),
        ("a path as an identity", |j| {
            j.want.vector.as_mut().unwrap().identity = "../secret file".into()
        }),
    ];
    for (what, change) in refused {
        let mut job = job();
        change(&mut job);
        assert_eq!(job.check(), Err(Code::Refused), "{what}");
    }
    let mut large = job();
    large.bytes = MAX_ORIGINAL + 1;
    assert_eq!(large.check(), Err(Code::TooLarge));
}

#[test]
fn only_a_result_that_was_asked_for_under_that_version_is_included() {
    let want = job().want;
    assert_eq!(
        want.each(),
        [
            What::Thumbnail { edge: 256 },
            What::Thumbnail { edge: 1440 },
            What::Vector,
            What::Faces
        ]
    );
    let thumbnail = |edge, version| Made::Thumbnail {
        edge,
        version,
        provisional: false,
    };
    let vector = |identity: &str, pixels| Made::Vector {
        identity: identity.into(),
        pixels,
    };
    let faces = |version: &str| Made::Faces { version: version.into() };
    for made in [thumbnail(1440, 3), vector("eg2-1a2b3c4d", 1), faces("sface-d7911c85")] {
        assert!(want.includes(&made), "{made:?}");
        assert!(want.each().contains(&made.what()));
        assert!(!Want::default().includes(&made), "{made:?}");
    }
    for made in [
        thumbnail(1440, 4),
        thumbnail(512, 3),
        vector("eg2-1a2b3c4d", 2),
        vector("eg2-00000000", 1),
        faces("sface-00000000"),
    ] {
        assert!(!want.includes(&made), "{made:?}");
    }
}

#[test]
fn a_worker_that_lists_too_much_or_a_name_that_is_none_is_not_sound() {
    let can = Can {
        types: vec!["image/jpeg".into()],
        ..Default::default()
    };
    assert!(can.is_sound());
    let many = vec!["a".to_owned(); MAX_LISTED + 1];
    for bad in [vec![String::new()], vec!["a b".into()], vec!["a".repeat(101)], many] {
        assert!(
            !Can {
                faces: bad.clone(),
                ..can.clone()
            }
            .is_sound()
        );
        let pack = Pack {
            id: "eg2".into(),
            dim: 768,
            identity: "eg2-1a2b3c4d".into(),
            previous: bad,
        };
        assert!(
            !Can {
                search: vec![pack],
                ..can.clone()
            }
            .is_sound()
        );
    }
}

/// So that it can be used, and later moved, without the rest of fotela.
#[test]
fn the_contract_depends_on_no_other_fotela_crate() {
    // A checkout on Windows may end its lines with `\r\n`.
    let manifest = include_str!("../Cargo.toml").replace("\r\n", "\n");
    let (_, after) = manifest.split_once("\n[dependencies]\n").unwrap();
    let own: Vec<&str> = after
        .lines()
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(own, ["serde.workspace = true"]);
    assert!(!after.contains("fotela-"));
}
