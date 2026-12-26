# ADR 0012. Our own small MCP server, with access keys

Status: accepted, 2026-12-26

**Decision.** The server speaks MCP at `/mcp` with about 300 lines of our own code. AI apps sign in with access keys, not with OAuth. The official Rust client, `rmcp`, is used in the tests only.

**Why not the official SDK for the server.** Since revision 2026-07-28 the protocol has no sessions: each request is one HTTP POST with one JSON answer. We offer only tools, so there are five methods to answer. The SDK would add its own transport next to our Host and Origin checks, request log and error handling. The risk of our own code is that it misreads the specification, so the tests let the official client build and run a workflow in both the new and the old style of the protocol.

**Why two styles.** Apps from before July 2026 start with `initialize`. The specification allows a server to support both. Revision 2025-03-26 is left out, because it demands batches.

**Why access keys.** Squidfeet has one user and usually no public address. OAuth needs a login page for apps, app registration and token renewal, and every major local app also accepts a fixed header. OAuth becomes necessary for Claude on the web, and can be added next to the keys.

**Why some actions have no tool.** An approval is worth nothing if the program that prepared the content can also approve it. The same is true for an unclear request. Deleting cannot be undone. The tools are missing for every key, so no setting can switch them on by mistake.

**Why the tools call the functions of the web interface.** Both ways then have the same checks, locks and log entries. The tools only translate: they cut long data, place steps on the canvas and write errors that name the step.
