# Use Squidfeet from Claude and other AI apps

This page is about AI apps that use Squidfeet. For workflows that use other MCP servers, see [the engine](engine.md#tools-of-other-mcp-servers).

Squidfeet has an MCP server at `/mcp`. MCP, the Model Context Protocol, is an open protocol with which AI apps use tools of other programs. An AI app can then build a workflow from your description, run it, look at what failed, and correct it. You see the result on the canvas.

## Connect
1. Open **Settings**, then **AI apps**. Name the app, choose what it may do, and create an access key. The key is shown once.
2. For Claude Code, run the command that the page shows:

   ```sh
   claude mcp add --transport http squidfeet http://localhost:8600/mcp --header "Authorization: Bearer sqf_…"
   ```

   Another app needs the address `http://localhost:8600/mcp`, the transport “Streamable HTTP” and the header `Authorization: Bearer sqf_…`.
3. Ask for something, such as “Build a Squidfeet workflow that fetches this address every morning and asks me before it continues.”

The app must run on the same computer as Squidfeet, or reach it at your [`PUBLIC_URL`](setup.md). Claude on the web cannot use it yet: it connects from Anthropic's servers, so it needs a public address, and it signs in with OAuth, which Squidfeet does not offer.

## What a key allows

| Level | Tools |
|---|---|
| Look | `workflow_guide`, `list_workflows`, `get_workflow`, `check_workflow`, `list_credentials`, `list_runs`, `get_run`, `get_step` |
| Look and run | Also `run_workflow`, `replay_run`, `stop_run` |
| Look, run and build | Also `list_server_tools`, `create_workflow`, `update_workflow`, `turn_on_workflow`, `turn_off_workflow` |

No key can approve a step, decide about an unclear request, delete a workflow, create a key, store a credential or allow a workflow to use one. Those need you, signed in to the web page.

## What to know before you give a key
- **A key that can build can do whatever a workflow can do.** It can send requests to other services, and it can remove an approval step from a draft and run that draft. A run that already waits for you keeps its own version, so its approval cannot be removed.
- **It never sees a stored secret, but it can use one.** An app that can build can change a workflow that you allowed to use a credential, and so send any request to the hosts of that credential. Allow a credential only where you would trust the app with that service.
- **An AI app reads the data of your runs.** Text from a website or a webhook can contain instructions that try to mislead it. The server tells the app to treat such data only as information, but that is a request and not a protection. Give “Look and run” to an app that reads untrusted data and does not need to build.
- **The app's provider receives what the app reads**, including the data in your runs.
- Each change and each start by an app is in **Activity**, with the name of its key.
- Delete a key under Settings, and it stops working at once. Changing your password does not delete keys.

## Limits

| What | Limit |
|---|---|
| Requests with one key | 240 in a minute |
| Size of a request | 1 MB |
| Waiting time of `run_workflow` and `replay_run` | 50 seconds. The run continues, and `get_run` gives its result later |
| Output of a step in `get_run` | Cut after 1,500 characters. `get_step` gives up to 60,000 |

## Protocol
Revision 2026-07-28, and 2025-11-25 and 2025-06-18 for older apps. The server is stateless, answers with JSON, and offers tools only. [ADR 0012](decisions/0012-mcp-server.md) has the reasons.
