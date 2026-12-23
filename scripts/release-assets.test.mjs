import assert from 'node:assert/strict'
import test from 'node:test'
import { required, check } from './release-assets.mjs'

const tag = 'v1.0.0-rc.2'
const full = required(tag).map(name => ({ name, size: 10, state: 'uploaded' }))
test('all seven files have signatures', () => {
  assert.equal(full.length, 14)
  check(tag, full)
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
