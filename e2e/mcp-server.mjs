// A small MCP server for the browser tests, without dependencies: node e2e/mcp-server.mjs <port>
import { createServer } from 'node:http';

const TOOLS = [{
  name: 'search_jobs', title: 'Search jobs', description: 'Finds open jobs in a city.',
  inputSchema: { type: 'object', properties: { city: { type: 'string', description: 'Name of the city' }, limit: { type: 'integer' } }, required: ['city'] },
}];

function answer({ method, params }) {
  if (method === 'tools/list') return { tools: TOOLS, ttlMs: 0, cacheScope: 'private' };
  const { city, limit = 1 } = params.arguments;
  const jobs = Array.from({ length: limit }, (_, i) => ({ title: `Engineer ${i + 1}`, city }));
  return { content: [{ type: 'text', text: JSON.stringify({ jobs }) }], structuredContent: { jobs }, isError: false };
}

createServer(async (req, res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  const message = JSON.parse(body);
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: { resultType: 'complete', ...answer(message) } }));
}).listen(Number(process.argv[2]));
