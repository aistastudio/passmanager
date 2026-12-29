import { createHash } from 'node:crypto'
import { createReadStream } from 'node:fs'
import { join } from 'node:path'

export async function checksumContents(directory, filenames) {
  const lines = []
  for (const filename of [...filenames].sort()) {
    const hash = createHash('sha256')
    for await (const chunk of createReadStream(join(directory, filename))) {
      hash.update(chunk)
    }
    lines.push(`${hash.digest('hex')}  ${filename}\n`)
  }
  return lines.join('')
}
