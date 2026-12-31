//! Reading a transcript that changes. This is the only test in its file, so in
//! a process of its own: the core remembers just the transcript it read last,
//! and tests beside this one would make it forget.

use cswap_core::agents::details_in;
use std::fs;

#[test]
fn a_growing_transcript_is_read_on_and_a_new_one_from_the_start() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("p");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("grow.jsonl");
    let say = |text: &str| serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}).to_string();
    let reply = || details_in(&[tmp.path().to_path_buf()], "grow", None).unwrap().unwrap().last_reply;
    let (one, two) = (say("one"), say("two"));
    fs::write(&file, format!("{one}\n{}", &two[..20])).unwrap();
    assert_eq!(reply().as_deref(), Some("one"));
    fs::write(&file, format!("{one}\n{two}")).unwrap();
    assert_eq!(reply().as_deref(), Some("two"));
    fs::write(&file, format!("{one}\n{two}\n{}\n", say("three"))).unwrap();
    assert_eq!(reply().as_deref(), Some("three"));
    fs::write(&file, format!("{one}\n")).unwrap();
    assert_eq!(reply().as_deref(), Some("one"));
}
