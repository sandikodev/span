import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js'
import { createHostMcpServer } from './server.js'

async function main() {
  const { server } = createHostMcpServer()
  const transport = new StdioServerTransport()
  await server.connect(transport)
}

main().catch((err) => {
  console.error('host-mcp fatal error:', err)
  process.exit(1)
})
