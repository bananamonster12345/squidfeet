# ADR 0013. A small MCP client in the server

Status: accepted, 2026-12-26

**Decision.** The step “MCP tool” calls one named tool of another MCP server over Streamable HTTP. The client is about 400 lines in `mcp_client.rs` and uses the same HTTP code as HTTP steps.

**Why not the official Rust library.** It brings its own connections and sessions. Our rules must hold for each request: the address check at the moment of connecting, no redirects, secrets only to their hosts, redaction, and one time limit for everything. The official library is used in the tests instead, as the server on the other side.

**How a call works.** The client asks for the list of tools in the revision 2026-07-28. If the server does not know it, the client starts a session in the older way. Then it calls the tool, and ends the session. Listing changes nothing, so any failure before the call itself can be repeated safely. It costs one extra request for each step with a new server, and up to five with an older one.

**Calls that must not repeat.** If the answer to a call is lost, the step becomes unclear and asks a person, as with a POST request ([ADR 0003](0003-effect-classes.md)). A server can mark a tool as harmless to repeat. We do not trust that mark, because the protocol calls it a hint. The person decides in the step.

**Not supported.** Servers that are local programs (stdio), because they would run foreign code next to the server, OAuth, tools that ask a question in between, and the transport from 2024 (HTTP+SSE).
