import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import * as crypto from 'node:crypto'

const workflow = readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8')
  .replaceAll('\r\n', '\n')

// Execute the actual github-script steps against in-memory files and release assets.
const AsyncFunction = (async () => {}).constructor
const [prepare, stage, draft] = Array.from(workflow.matchAll(/script: \|\n((?: {12}[^\n]+\n?)+)/g),
  ([, script]) => new AsyncFunction('process', 'require', 'github', 'context', script))

test('only tagged builds create drafts and all four packages contribute to the feed', () => {
  assert.match(workflow, /push:\n    tags: \['v\*'\]/)
  const [build, final] = workflow.split('\n  draft:')
  assert.doesNotMatch(build, /max-parallel|contents: write|createRelease|uploadReleaseAsset/)
  assert.match(build, /name: signed-\$\{\{ matrix.target }}/)
  assert.match(final, /needs: build/)
  assert.match(final, /contents: write/)
  assert.doesNotMatch(final, /secrets\./)
  assert.deepEqual(Array.from(workflow.matchAll(/- os: (.+)\n +target: (.+)\n +args: (.+)/g), m => m.slice(1)), [
    ['windows-latest', 'windows-x86_64', '--bundles nsis'],
    ['ubuntu-22.04', 'linux-x86_64', '--bundles appimage'],
    ['macos-latest', 'darwin-aarch64', '--target aarch64-apple-darwin --bundles app,dmg'],
    ['macos-latest', 'darwin-x86_64', '--target x86_64-apple-darwin --bundles app,dmg'],
  ])
  const cargo = ['crates/discovery', 'crates/twitch', 'src-tauri'].map(dir => 'cargo test --locked --manifest-path ' + dir + '/Cargo.toml')
  for (const step of ['npm ci', 'npm run check', 'npm run build', ...cargo]) {
    assert.ok(workflow.includes('- run: ' + step))
    assert.ok(workflow.indexOf(step) < workflow.indexOf('secrets.TAURI_SIGNING_PRIVATE_KEY'))
  }
  for (const input of ['actions/upload-artifact@', 'actions/download-artifact@', 'merge-multiple: true',
    '--config src-tauri/tauri.release.conf.json ${{ matrix.args }}', 'secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD',
    'libdbus-1-dev', 'tauri.js build --ci']) {
    assert.ok(workflow.includes(input), input)
  }
})

const env = {
  GITHUB_REF_NAME: 'v1.0.0', GITHUB_REPOSITORY: 'someone/RandomTTV',
}

async function configuration(overrides, version = '1.0.0', key = ' public-key\n') {
  let config
  await prepare({ env: { ...env, ...overrides } }, name => {
    assert.equal(name, 'node:fs')
    return {
      readFileSync(path) {
        if (path === 'src-tauri/updater.pub') return key
        assert.equal(path, 'src-tauri/tauri.conf.json')
        return JSON.stringify({ version })
      },
      writeFileSync(path, data) {
        assert.equal(path, 'src-tauri/tauri.release.conf.json')
        config = JSON.parse(data)
      },
    }
  })
  return config
}

test('packaging embeds only the public updater key and actual repository URL', async () => {
  assert.deepEqual(await configuration(), {
    build: { beforeBuildCommand: null },
    bundle: { createUpdaterArtifacts: true },
    plugins: { updater: { pubkey: 'public-key', requireSignedVersion: true, endpoints: [
      'https://github.com/someone/RandomTTV/releases/latest/download/latest.json',
    ] } },
  })
  await assert.rejects(configuration({ GITHUB_REF_NAME: 'v2.0.0' }), /stable tag/)
  await assert.rejects(configuration({ GITHUB_REF_NAME: 'v1.0.0-rc' }, '1.0.0-rc'), /stable tag/)
  await assert.rejects(configuration({}, '1.0.0', '  '), /Missing public key/)
})

const targets = {
  'windows-x86_64': 'nsis/RandomTTV_1.0.0_x64-setup.exe',
  'linux-x86_64': 'appimage/RandomTTV_1.0.0_amd64.AppImage',
  'darwin-aarch64': 'macos/RandomTTV.app.tar.gz',
  'darwin-x86_64': 'macos/RandomTTV.app.tar.gz',
}
const signature = Buffer.from('comment\ndata\ntrusted comment: time\tversion:1.0.0\n').toString('base64')

async function buildAll(duplicate = false) {
  const packages = new Map()
  await Promise.all(Object.entries(targets).map(async ([TARGET, source]) => {
    const arch = TARGET.startsWith('darwin-') ? TARGET.split('-')[1] + '-apple-darwin/' : ''
    const root = 'src-tauri/target/' + arch + 'release/bundle/'
    const input = [source, source + '.sig', 'dmg/RandomTTV.dmg', 'credentials.key'].map(f => root + f)
    const fs = {
      mkdirSync(path) { assert.equal(path, 'staged') },
      readdirSync(dir) {
        const files = input.filter(f => f.startsWith(dir)).map(f => f.slice(dir.length))
        return duplicate ? files.concat(files) : files
      },
      copyFileSync(from, to) {
        assert.ok(input.includes(from) && !from.endsWith('.key'))
        const path = to.replace(/^staged\//, 'packages/')
        assert.ok(!packages.has(path), 'target names must never collide')
        packages.set(path, Buffer.from(from.endsWith('.sig') ? signature : TARGET))
      },
    }
    await stage({ env: { ...env, TARGET } }, () => fs)
  }))
  return packages
}

function repository(override = {}) {
  const uploads = new Map()
  const releases = []
  const repos = {
    async createRelease(data) {
      assert.equal(data.draft, true)
      assert.equal(data.tag_name, env.GITHUB_REF_NAME)
      releases.push({ ...data, id: 4, assets: [] })
      return { data: releases[0] }
    },
    async uploadReleaseAsset({ release_id, name, data, headers }) {
      assert.equal(release_id, 4)
      assert.equal(headers['content-type'], name === 'latest.json' ? 'application/json' : 'application/octet-stream')
      assert.ok(!uploads.has(name))
      uploads.set(name, data)
      const digest = 'sha256:' + crypto.createHash('sha256').update(data).digest('hex')
      const asset = { state: 'uploaded', name, digest, ...override }
      releases[0].assets.push(asset)
      return { data: asset }
    },
  }
  const github = { rest: { repos }, paginate: async () => releases }
  return {
    uploads, releases,
    run(packages) {
      const fs = { readFileSync: file => packages.get(file) }
      return draft({ env }, mod => mod === 'node:fs' ? fs : crypto, github, { repo: {} })
    },
  }
}

test('parallel staging produces ten distinct assets, then uploads one complete feed last', async () => {
  const packages = await buildAll()
  assert.equal(packages.size, 10)
  const repo = repository()
  await repo.run(packages)
  assert.equal(repo.uploads.size, 11)
  assert.equal([...repo.uploads.keys()].at(-1), 'latest.json')
  const feed = JSON.parse(repo.uploads.get('latest.json'))
  assert.equal(feed.version, '1.0.0')
  assert.deepEqual(Object.keys(feed.platforms), Object.keys(targets))
  for (const [target, entry] of Object.entries(feed.platforms)) {
    assert.equal(entry.signature, signature)
    const url = new URL(entry.url)
    assert.equal(url.origin, 'https://github.com')
    assert.ok(url.pathname.startsWith('/someone/RandomTTV/releases/download/v1.0.0/'))
    const file = url.pathname.split('/').at(-1)
    assert.ok(!file.endsWith('.dmg'))
    assert.equal(repo.uploads.get(file).toString(), target)
  }
  await repo.run(packages)
  assert.equal(repo.releases.length, 1)
  repo.releases[0].assets[0].digest = 'changed'
  await assert.rejects(repo.run(packages), /conflicting/)
  repo.releases[0].draft = false
  await assert.rejects(repo.run(packages), /published/)
})

test('fail before writing a feed for ambiguous files, wrong signed versions or upload errors', async () => {
  await assert.rejects(buildAll(true), /Expected one/)
  for (const [data, error] of [['', /Empty/], ['invalid', /Wrong signed/], [Buffer.from('a\nb\nversion:9.0.0').toString('base64'), /Wrong signed/]]) {
    const packages = await buildAll()
    packages.set('packages/RandomTTV_1.0.0_linux-x86_64.AppImage.sig', Buffer.from(data))
    const repo = repository()
    await assert.rejects(repo.run(packages), error)
    assert.equal(repo.releases.length, 0)
  }
  for (const override of [{ state: 'starter' }, { digest: '?' }, { name: 'wrong' }]) {
    const repo = repository(override)
    await assert.rejects(repo.run(await buildAll()), /verification failed/)
    assert.equal(repo.uploads.has('latest.json'), false)
  }
})
