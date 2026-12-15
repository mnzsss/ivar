//! Every hall MCP server runs through `ivar mcp proxy`, so no code asks
//! whether one does.

#![allow(clippy::unwrap_used)]

#[test]
fn no_code_asks_whether_an_mcp_server_is_proxied() {
    let output = std::process::Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR")])
        .args(["grep", "-n", "is_proxied", "--", "src", "tests/unit"])
        .output()
        .unwrap();
    let found = String::from_utf8(output.stdout).unwrap();
    assert!(
        found.is_empty(),
        "every MCP server is proxied; remove these branches:\n{found}"
    );
}
