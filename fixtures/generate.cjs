// Regenerates every fixture from the current JavaScript sources.
//   node fixtures/generate.cjs
// Each file in fixtures/gen (other than load.cjs) writes one or more fixtures.
const fs = require('node:fs')
const path = require('node:path')

const dir = path.join(__dirname, 'gen')
for (const file of fs.readdirSync(dir).sort()) {
    if (file.endsWith('.cjs') && file !== 'load.cjs') require(path.join(dir, file))
}
