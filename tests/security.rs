#[test]
fn private_decisions() {
    let client = debugbundle::security(&"2".repeat(64), 1, "acme").unwrap();
    let body = client.sign_in_failed(Some("opaque-7")).unwrap();
    assert!(body.contains("384daec88bf9ab16f35e05ca7b50954529d67e194db4d0cf6458c12c045a0da5"));
    assert!(!body.contains("opaque-7"));
    assert!(!client.sign_in_failed(None).unwrap().contains("account_ref"));
    assert!(client.access_denied("actor", "other").is_none());
    assert!(client.access_denied("actor", "data_export").is_some());
    assert!(client
        .framework_decision("sign_in_failed")
        .unwrap()
        .contains("framework.decision"));
    assert!(client.framework_decision("other").is_none());
    assert!(client.credential_revoked_use("id").is_some());
    assert!(client.sign_in_failed(Some("person@example.org")).is_none());

    let framework_only = debugbundle::security_framework();
    assert!(framework_only
        .framework_decision("account_locked")
        .unwrap()
        .contains("framework.decision"));
    assert!(framework_only.sign_in_failed(None).is_some());
    assert!(framework_only.sign_in_failed(Some("opaque-7")).is_none());
    assert!(framework_only
        .access_denied("actor", "data_export")
        .is_none());
    assert!(debugbundle::security(&"2".repeat(64), 0, "acme").is_none());
}
