mod common;

#[test]
fn batch_errors_are_distinct_from_an_unknown_item() {
    let s = common::Sandbox::new();
    let session = s.json(".", &["search", "session", "create"]);
    let id = session["session_id"].as_str().unwrap();
    for action in ["select", "exclude", "pending"] {
        s.expect_exit(".", &["search", action, id], 2);
        let result = s.json(".", &["search", action, id, id, id]);
        assert_eq!(result[0]["outcome"], "not_found");
        assert_eq!(result.as_array().unwrap().len(), 1);
    }
    s.json(".", &["search", "session", "delete", id]);
    s.failure(
        ".",
        &["search", "select", id, id],
        "search_session_not_found",
    );
    assert!(!s.path(".ai4ld").exists());
}
