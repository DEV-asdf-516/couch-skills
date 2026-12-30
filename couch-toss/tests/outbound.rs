mod support;

use std::fs;
use std::process::Output;

use couch_toss::outbound::{APPROVALS_FILE, Approvals, scan, sha256, unscanned};
use couch_toss::store::Store;
use support::{Workspace, stderr};

fn blocked(path: &str, text: &str) -> String {
    let error = scan(path, text.as_bytes(), &Approvals::default()).unwrap_err();
    assert_eq!(error.code, "BLOCKED_SECRET");
    error.message
}

#[test]
fn each_hit_names_path_and_rule_but_not_the_value() {
    let key = format!("sk-{}", "a1B2".repeat(6));
    let private_key = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----",
        "QUJD".repeat(12)
    );
    for (path, value, rule) in [
        ("src/a.rs", key.as_str(), "credential"),
        ("src/a.rs", private_key.as_str(), "credential"),
        ("unit.log", "someone.name@company.co.kr", "email-address"),
        ("unit.log", "010-1234-5678", "phone-number"),
        ("unit.log", "01012345678", "phone-number"),
        ("unit.log", "02-123-4567", "phone-number"),
        ("unit.log", "+82 10-1234-5678", "phone-number"),
        ("unit.log", "+821012345678", "phone-number"),
        ("unit.log", "(415) 555-0132", "phone-number"),
        ("config/.env", "MODE=x", "credential-file-name"),
        ("config/.env.local:1-3", "MODE=x", "credential-file-name"),
        ("id_ed25519", "x", "credential-file-name"),
        ("certificates/server.pem", "x", "credential-file-name"),
    ] {
        let message = blocked(path, &format!("first\nvalue {value} end\n"));
        assert!(message.starts_with(&format!("{path}: {rule}")), "{message}");
        assert!(!message.contains(value), "{message}");
    }
    let message = blocked("unit.log", "a\nmail x@company.com\ncall 010-1234-5678\n");
    assert!(message.contains("email-address in line 2"), "{message}");
    assert!(message.contains("phone-number in line 3"), "{message}");
}

#[test]
fn ordinary_text_passes() {
    let text = "0.01012345678 2026-12-11 12:30:00 1.2.3-4567 pkg@4.17.21 @types/node\n\
        123e4567-e89b-12d3-a456-426614174000 1765432100 +100 +1234567 127.0.0.1\n";
    scan("data.json", text.as_bytes(), &Approvals::default()).unwrap();
    scan(".env.example", b"MODE=x", &Approvals::default()).unwrap();
}

const CODE: &str = "src/a.ts";
const YAML: &str = ".github/workflows/a.yml";
const ENV: &str = ".env.example";

fn check_lines(lines: &[(&str, &str)], rule: Option<&str>) {
    for (path, line) in lines {
        let head = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
        let whole = format!("first\n{line}\n");
        let patch = format!("{head}@@ -0,0 +1 @@\n+{line}\n");
        for (name, text, number) in [(*path, whole, 2), ("changes.patch", patch, 5)] {
            let result = scan(name, text.as_bytes(), &Approvals::default());
            let expected = rule.map(|rule| {
                let hash = sha256(text.as_bytes());
                format!("{path}: {rule} in line {number} (sha256 {hash})")
            });
            let message = result.err().map(|error| error.message);
            assert_eq!(message, expected, "{name}: {line}");
        }
    }
}

#[test]
fn a_credential_name_without_a_literal_passes() {
    check_lines(
        &[
            (CODE, "const token = text.trim();"),
            (CODE, r"const TOKEN = /\{([mc])\}/g;"),
            (CODE, "token: accessTokenOfTheUser,"),
            (
                CODE,
                "function open(password: string, secret: SecretString) {",
            ),
            (CODE, "const password: string = readPassword();"),
            (CODE, r#"const password = "1234567";"#),
            (CODE, r#"const password: string = "1234567";"#),
            (CODE, "const token = `${session.token}`;"),
            (CODE, r#"log("token: " + describe(value));"#),
            (CODE, r#"log("token: " + describe(value) + " end");"#),
            ("src/a.rs", "let token = std::str::from_utf8(x);"),
            ("src/a.rs", "pub token: Option<String>,"),
            ("src/a.py", "client = Client(token=access_token_value)"),
            (YAML, "id-token: write"),
            (YAML, "id-token: write # needed to publish the package"),
            (YAML, "permissions: {id-token: write, contents: read}"),
            (YAML, "TOKEN: ${{ secrets.GITHUB_TOKEN }}"),
            (YAML, "TOKEN: \"${{ secrets.GITHUB_TOKEN }}\""),
            (YAML, "token: 1234567"),
            (YAML, "run: token=$(gh auth token) && deploy --all-regions"),
            (
                YAML,
                "run: echo \"token=$GITHUB_TOKEN\" >> \"$GITHUB_OUTPUT\"",
            ),
            ("a.json", r#""token": 1234567,"#),
            (
                "a.json",
                r#""password": {"type": "string", "minLength": 8},"#,
            ),
            (ENV, "TOKEN=1234567"),
            (ENV, "TOKEN=${OTHER_TOKEN}"),
            (ENV, "TOKEN=$OTHER_TOKEN"),
            ("a.sh", "TOKEN=${OTHER_TOKEN:-}"),
            ("a.sh", "TOKEN=\"$OTHER_TOKEN\""),
            ("a.sh", "export TOKEN=$OTHER_TOKEN; deploy"),
            ("a.sh", "TOKEN=1234567 deploy"),
        ],
        None,
    );
}

#[test]
fn a_credential_name_with_a_literal_of_eight_characters_is_a_hit() {
    check_lines(
        &[
            (CODE, r#"const password = "12345678";"#),
            (CODE, "const password = '비밀번호입니다요';"),
            (CODE, r#"const password: string = "12345678";"#),
            (CODE, r#"const a = { token: b, password: "12345678" };"#),
            (CODE, r#"const a = "{\"password\": \"12345678\"}";"#),
            (CODE, r#"// don't print it: password = '12345678'"#),
            (CODE, r#"const password = "1234"#),
            (CODE, r#"const token = "[REDACTED:x]";"#),
            ("src/a.rs", r#"const API_KEY: &'static str = "12345678";"#),
            ("src/a.rs", r#"let token = b"12345678";"#),
            ("src/a.rs:1-9", r#"let token = "12345678";"#),
            (YAML, "token: 12345678"),
            (YAML, "password: my own pass"),
            (YAML, "password: |"),
            (YAML, "permissions: {token: 12345678, contents: read}"),
            (YAML, "run: TOKEN=12345678 deploy"),
            ("a.json", r#""token": 12345678,"#),
            ("a.toml", "token = 12345678"),
            ("a.ini", "password = 12345678"),
            ("a.properties", "db.password=12345678"),
            (ENV, "TOKEN=12345678"),
            (ENV, "TOKEN=${OTHER_TOKEN:-12345678}"),
            ("a.sh", "export TOKEN=12345678"),
            ("a.sh", "deploy --token 12345678"),
            ("unit.log", "started with TOKEN=12345678"),
        ],
        Some("credential"),
    );
}

#[test]
fn known_key_formats_are_hits_in_any_expression() {
    let letters = "a1B2".repeat(9);
    let keys = [
        format!("sk-{letters}"),
        format!("sk_live_{letters}"),
        format!("whsec_{letters}"),
        format!("ghp_{letters}"),
        format!("github_pat_{letters}"),
        format!("glpat-{letters}"),
        format!("xoxb-{letters}"),
        format!("xapp-{letters}"),
        format!("AKIA{}", "A1B2".repeat(4)),
        format!("AIza{}", &letters[..35]),
        format!("ya29.{letters}"),
        format!("GOCSPX-{letters}"),
        format!("npm_{letters}"),
        format!("hf_{letters}"),
        format!("pypi-{letters}"),
        format!("SG.{letters}.{letters}"),
        format!("eyJ{letters}.{letters}.{letters}"),
        format!("Authorization: Basic {letters}"),
        format!("Bearer {letters}"),
        format!("-----BEGIN PRIVATE KEY-----{letters}{letters}-----END PRIVATE KEY-----"),
    ];
    for key in keys {
        let lines = [format!("open({key})"), format!("token = read({key})")];
        check_lines(&[(CODE, &lines[0]), (CODE, &lines[1])], Some("credential"));
    }
}

#[test]
fn reserved_addresses_and_ssh_remotes_are_not_personal_data() {
    check_lines(
        &[
            (
                CODE,
                "demo@example.invalid a@example.com b@mail.example.org",
            ),
            (
                CODE,
                "a@example.net b@host.example c@host.test d@host.localhost",
            ),
            (CODE, "git@github.com:a/b.git"),
            (CODE, "ssh://me@host/x"),
            (CODE, "ssh://me@host.company.com/x"),
        ],
        None,
    );
    check_lines(
        &[
            (CODE, "a@example.com someone@company.com"),
            (CODE, "someone@company.com:a/b"),
            (CODE, "someone@example.com.company.com"),
            (CODE, "someone@myexample.com"),
            (CODE, "contact git@company.com for support"),
            (CODE, "git@company.com."),
            (CODE, "git@company.com: for support"),
        ],
        Some("email-address"),
    );
}

#[test]
fn a_patch_is_judged_file_by_file() {
    let safe = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-1234567890\n+1234567891\n";
    let mail = "diff --git a/AUTHORS b/AUTHORS\n--- a/AUTHORS\n+++ b/AUTHORS\n@@ -0,0 +1 @@\n+someone@company.com\n";
    let secret_name = "diff --git a/.env b/settings\nsimilarity index 100%\nrename from .env\nrename to settings\n";
    scan("changes.patch", safe.as_bytes(), &Approvals::default()).unwrap();
    let message = blocked("changes.patch", &format!("{safe}{mail}{secret_name}"));
    assert!(
        message.starts_with("AUTHORS: email-address in line 5"),
        "{message}"
    );
    assert!(
        message.contains("settings: credential-file-name"),
        "{message}"
    );
    assert!(!message.contains("src/a.rs"), "{message}");

    let mut approvals = Approvals::default();
    approvals
        .allow("AUTHORS", &sha256(mail.as_bytes()))
        .unwrap();
    scan(
        "changes.patch",
        format!("{safe}{mail}").as_bytes(),
        &approvals,
    )
    .unwrap();
    let changed = mail.replace("someone", "another");
    scan("changes.patch", changed.as_bytes(), &approvals).unwrap_err();
}

#[test]
fn binary_content_is_listed_as_not_scanned() {
    assert_eq!(unscanned("a.dat", b"a\0b"), ["a.dat"]);
    assert!(unscanned("a.txt", "가".as_bytes()).is_empty());
    let patch = "diff --git a/a.dat b/a.dat\nindex 0..1 100644\nGIT binary patch\nliteral 1\nIc${MZ00031\n\ndiff --git a/b b/b\nold mode 100644\nnew mode 100755\n";
    assert_eq!(unscanned("changes.patch", patch.as_bytes()), ["a.dat"]);
}

#[test]
fn binary_content_needs_an_approval_of_its_path_and_bytes() {
    for content in [b"a\0b".as_slice(), b"BZh9\xff\xfe"] {
        let hash = sha256(content);
        let error = scan("a.dat", content, &Approvals::default()).unwrap_err();
        assert_eq!(error.code, "BLOCKED_SECRET");
        assert_eq!(
            error.message,
            format!("a.dat: binary-not-scanned (sha256 {hash})")
        );
        let mut approvals = Approvals::default();
        approvals.allow("a.dat", &hash).unwrap();
        scan("a.dat", content, &approvals).unwrap();
        assert_eq!(unscanned("a.dat", content), ["a.dat"]);
        scan("b.dat", content, &approvals).unwrap_err();
        scan("a.dat", b"a\0c", &approvals).unwrap_err();
    }
}

#[test]
fn only_the_binary_section_of_a_patch_needs_an_approval() {
    let workspace = Workspace::new();
    let root = workspace.repository();
    fs::write(root.join("a.txt"), "old\n").unwrap();
    fs::write(root.join("image.dat"), b"old\0").unwrap();
    workspace.git(&["add", "--all"]);
    workspace.git(&["commit", "--quiet", "--message", "base"]);
    fs::write(root.join("a.txt"), "new\n").unwrap();
    let patch = |bytes: &[u8]| {
        fs::write(root.join("image.dat"), bytes).unwrap();
        let mut git = workspace.command(workspace.path("bin/git"));
        let output = git.args(["diff", "--binary"]).output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let changes = patch(b"new\0");
    let section = &changes[changes.rfind("diff --git ").unwrap()..];
    let hash = sha256(section.as_bytes());
    assert_eq!(
        blocked("changes.patch", &changes),
        format!("image.dat: binary-not-scanned (sha256 {hash})")
    );

    let mut approvals = Approvals::default();
    approvals.allow("image.dat", &hash).unwrap();
    scan("changes.patch", changes.as_bytes(), &approvals).unwrap();
    assert_eq!(
        unscanned("changes.patch", changes.as_bytes()),
        ["image.dat"]
    );
    let other = patch(b"other\0");
    let error = scan("changes.patch", other.as_bytes(), &approvals).unwrap_err();
    assert_eq!(error.code, "BLOCKED_SECRET");
}

fn allow(workspace: &Workspace, session: &str, path: &str, hash: &str) -> Output {
    workspace
        .command(env!("CARGO_BIN_EXE_couch-toss"))
        .env("CLAUDE_CODE_SESSION_ID", session)
        .args(["allow", path, hash])
        .output()
        .unwrap()
}

#[test]
fn an_approval_covers_only_its_path_and_content() {
    let workspace = Workspace::new();
    let store = Store::open(&workspace.repository()).unwrap();
    let workflow = store.find_or_create("a").unwrap();
    let content = b"mail x@company.com";
    let hash = sha256(content);

    let output = allow(&workspace, "other", "unit.log", &hash);
    assert!(stderr(&output).starts_with("error[WORKFLOW_NOT_FOUND]"));
    let output = allow(&workspace, "a", "unit.log", "abc");
    assert!(stderr(&output).starts_with("error[INVALID_APPROVAL]"));
    assert!(
        workflow
            .read::<Approvals>(APPROVALS_FILE)
            .unwrap()
            .is_none()
    );

    let output = allow(&workspace, "a", "unit.log", &hash);
    assert!(output.status.success(), "{}", stderr(&output));
    let approvals = workflow.read::<Approvals>(APPROVALS_FILE).unwrap();
    let approvals = approvals.unwrap().value;
    scan("unit.log", content, &approvals).unwrap();
    for (path, content) in [
        ("other.log", content.as_slice()),
        ("unit.log", b"mail y@company.com"),
    ] {
        let error = scan(path, content, &approvals).unwrap_err();
        assert_eq!(error.code, "BLOCKED_SECRET");
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn png(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in chunks {
        let body = [kind.as_slice(), data].concat();
        bytes.extend((data.len() as u32).to_be_bytes());
        bytes.extend(&body);
        bytes.extend(crc32(&body).to_be_bytes());
    }
    bytes
}

fn header(width: u32, height: u32, depth: u8, colour: u8, interlace: u8) -> Vec<u8> {
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend([depth, colour, 0, 0, interlace]);
    header
}

fn pixels(raw: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(raw, 6)
}

fn image() -> Vec<u8> {
    png(&[
        (b"IHDR", header(2, 2, 8, 6, 0)),
        (b"pHYs", vec![0, 0, 11, 19, 0, 0, 11, 19, 1]),
        (b"IDAT", pixels(&[0; 18])),
        (b"IEND", Vec::new()),
    ])
}

#[test]
fn a_png_that_holds_only_pixels_needs_no_approval() {
    let interlaced = png(&[
        (b"IHDR", header(1, 1, 8, 0, 1)),
        (b"IDAT", pixels(&[0, 7])),
        (b"IEND", Vec::new()),
    ]);
    for content in [image(), interlaced] {
        scan("icon.png", &content, &Approvals::default()).unwrap();
        assert_eq!(unscanned("icon.png", &content), ["icon.png"]);
    }
}

#[test]
fn a_png_with_room_for_other_bytes_needs_an_approval() {
    let mut trailing = image();
    trailing.extend(b"token");
    let mut broken = image();
    let at = broken.len() - 20;
    broken[at] ^= 1;
    let iend = || (b"IEND", Vec::new());
    let ihdr = || (b"IHDR", header(2, 2, 8, 6, 0));
    let text = png(&[
        ihdr(),
        (b"tEXt", b"Comment\0hello".to_vec()),
        (b"IDAT", pixels(&[0; 18])),
        iend(),
    ]);
    let short = png(&[ihdr(), (b"IDAT", pixels(&[0; 17])), iend()]);
    let unknown = png(&[
        ihdr(),
        (b"abCd", vec![1]),
        (b"IDAT", pixels(&[0; 18])),
        iend(),
    ]);
    let mut padded = pixels(&[0; 18]);
    padded.push(0);
    let padded = png(&[ihdr(), (b"IDAT", padded), iend()]);
    for content in [trailing, broken, text, short, unknown, padded] {
        let hash = sha256(&content);
        let error = scan("icon.png", &content, &Approvals::default()).unwrap_err();
        assert_eq!(
            error.message,
            format!("icon.png: binary-not-scanned (sha256 {hash})")
        );
    }
}

#[test]
fn a_patch_that_adds_a_png_needs_no_approval_unless_its_bytes_are_hidden() {
    let workspace = Workspace::new();
    let root = workspace.repository();
    fs::write(root.join("a.txt"), "old\n").unwrap();
    workspace.git(&["add", "--all"]);
    workspace.git(&["commit", "--quiet", "--message", "base"]);
    let patch = |bytes: &[u8]| {
        fs::write(root.join("icon.png"), bytes).unwrap();
        workspace.git(&["add", "--all"]);
        let mut git = workspace.command(workspace.path("bin/git"));
        let output = git.args(["diff", "--cached", "--binary"]).output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };

    let changes = patch(&image());
    assert!(changes.contains("GIT binary patch\nliteral "));
    scan("changes.patch", changes.as_bytes(), &Approvals::default()).unwrap();
    assert_eq!(unscanned("changes.patch", changes.as_bytes()), ["icon.png"]);

    let delta = changes.replacen("\nliteral ", "\ndelta ", 1);
    let mut trailing = image();
    trailing.extend(b"token");
    for changes in [delta, patch(&trailing), patch(b"a\0b")] {
        let error = scan("changes.patch", changes.as_bytes(), &Approvals::default());
        let message = error.unwrap_err().message;
        assert!(
            message.starts_with("icon.png: binary-not-scanned"),
            "{message}"
        );
    }
}
