    use super::*;
    use super::check::{is_falsy, is_truthy};

    #[test]
    fn semver_ordering() {
        assert!(is_newer("0.2.5", "0.2.4"));
        assert!(is_newer("v0.3.0", "0.2.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.2.5", "0.2.5-rc1"));
        assert!(!is_newer("0.2.4", "0.2.4"));
        assert!(!is_newer("0.2.3", "0.2.4"));
        assert!(!is_newer("0.2.5-rc1", "0.2.5"));
        assert!(!is_newer("invalid", "0.2.4"));
    }

    #[test]
    fn extract_tag_parses_github_redirects() {
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases/tag/v0.2.5"),
            Some("0.2.5".to_string())
        );
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases/tag/v1.2.3?foo=1"),
            Some("1.2.3".to_string())
        );
        assert_eq!(
            extract_tag_from_url("https://github.com/abhi-arya1/world/releases"),
            None
        );
    }

    #[test]
    fn env_toggles_behave() {
        assert!(is_falsy("0"));
        assert!(is_falsy("false"));
        assert!(is_falsy("OFF"));
        assert!(is_falsy("no"));
        assert!(!is_falsy("1"));
        assert!(is_truthy("1"));
        assert!(is_truthy("true"));
        assert!(is_truthy("YES"));
        assert!(!is_truthy("0"));
    }

    #[test]
    fn parse_and_compute_sha256_checksum() {
        let manifest = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  world-v0.4.2-linux-x86_64.tar.gz\n\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *./World-v0.4.2-darwin-arm64.zip\n\
not-a-hash  broken.tar.gz\n";
        assert_eq!(
            parse_sha256_manifest(manifest, "world-v0.4.2-linux-x86_64.tar.gz").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256_manifest(manifest, "World-v0.4.2-darwin-arm64.zip").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(parse_sha256_manifest(manifest, "broken.tar.gz"), None);
        assert_eq!(parse_sha256_manifest(manifest, "missing.tar.gz"), None);

        // Verify real SHA-256 computation against known empty-file digest
        let tmp = std::env::temp_dir().join(format!("world-sha-test-{}", std::process::id()));
        std::fs::write(&tmp, b"").unwrap();
        let digest = compute_file_sha256(&tmp).unwrap();
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            digest,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
