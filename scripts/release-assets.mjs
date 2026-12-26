// The signed desktop/server distribution, shared by draft and public checks.
import { readdirSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export function required(tag) {
  if (!/^v\d+\.\d+\.\d+(?:-rc\.\d+)?$/.test(tag)) throw Error('Invalid release tag')
  const v = tag.slice(1)
  // Keep the public verification workflow usable for historical tags.
  const legacy = /^0\./.test(v) || /^1\.0\.0-rc\.[1-4]$/.test(v)
  return [`shellpp-${v}-windows-x64.zip`,
    ...(legacy ? [] : [`shellpp-${v}-windows-x64-setup.exe`, `shellpp-${v}-macos-arm64.zip`]),
    `shellpp-${v}-linux-x64.tar.gz`,
    `shellpp-server-${v}-docker-image.tar.gz`, `shellpp-server-${v}-linux-x64.tar.gz`,
    'shellpp.pdb', 'latest.json', 'SHA256SUMS'].flatMap(name => [name, name + '.minisig'])
}

export function check(tag, assets) {
  const absent = required(tag).filter(name =>
    assets.filter(a => a.name === name && a.size > 0 && a.state === 'uploaded').length !== 1)
  if (absent.length) throw Error('Missing, duplicate or incomplete assets: ' + absent.join(', '))
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [, , tag, dir] = process.argv
  const files = required(tag)
  if (dir) {
    check(tag, readdirSync(dir).map(name => ({
      name, size: statSync(join(dir, name)).size, state: 'uploaded'
    })))
  } else {
    // Anonymous access catches a published tag with files only in a draft.
    const repo = process.env.GITHUB_REPOSITORY
    const response = await fetch(`https://api.github.com/repos/${repo}/releases/tags/${tag}`)
    if (!response.ok) throw Error('Public release lookup failed ' + response.status)
    const release = await response.json()
    if (release.draft || release.tag_name !== tag) throw Error('Not the public release')
    check(tag, release.assets)
  }
  console.log(files.join('\n'))
}
