import assert from 'node:assert/strict'
import test from 'node:test'
import { required, check } from './release-assets.mjs'

const tag = 'v1.0.0-rc.2'
const full = required(tag).map(name => ({ name, size: 10, state: 'uploaded' }))
test('historical releases through RC4 still require seven signed files', () => {
  for (const tag of ['v0.2.0', 'v1.0.0-rc.1', 'v1.0.0-rc.2', 'v1.0.0-rc.3', 'v1.0.0-rc.4']) {
    const files = required(tag)
    assert.equal(files.length, 14)
    assert.ok(files.includes(`shellpp-${tag.slice(1)}-windows-x64.zip`))
    assert.ok(!files.some(name => name.includes('-setup.exe') || name.includes('-macos-')))
    check(tag, files.map(name => ({ name, size: 10, state: 'uploaded' })))
  }
})
test('RC5 and later require all nine signed files, including both Windows packages', () => {
  for (const tag of ['v1.0.0-rc.5', 'v1.0.0-rc.6', 'v1.0.0-rc.7', 'v1.0.0-rc.10', 'v1.0.0', 'v1.0.1']) {
    const v = tag.slice(1)
    const files = [
      `shellpp-${v}-windows-x64.zip`, `shellpp-${v}-windows-x64-setup.exe`,
      `shellpp-${v}-macos-arm64.zip`, `shellpp-${v}-linux-x64.tar.gz`,
      `shellpp-server-${v}-docker-image.tar.gz`, `shellpp-server-${v}-linux-x64.tar.gz`,
      'shellpp.pdb', 'latest.json', 'SHA256SUMS'
    ].flatMap(name => [name, name + '.minisig'])
    assert.equal(required(tag).length, 18)
    const assets = files.map(name => ({ name, size: 10, state: 'uploaded' }))
    check(tag, assets)
    for (const missing of files) {
      assert.throws(() => check(tag, assets.filter(a => a.name !== missing)), missing)
    }
  }
})
test('empty publication, missing signature, wrong tag and incomplete uploads fail', () => {
  for (const assets of [[], full.slice(0, -1), full.concat(full[0]),
    [{ ...full[0], size: 0 }, ...full.slice(1)],
    [{ ...full[0], state: 'starter' }, ...full.slice(1)]]) {
    assert.throws(() => check(tag, assets))
  }
  assert.throws(() => check('v1.0.0', full))
  assert.throws(() => required('v1.0.0/../'))
})
