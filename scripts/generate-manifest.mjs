import fs from 'node:fs'
import path from 'node:path'
import { createHash } from 'node:crypto'

const limit = 100 * 1024 * 1024
const prefixes = ['Pal/Content/Paks/~mods/', 'Pal/Content/Paks/LogicMods/', 'Pal/Binaries/Win64/ue4ss/', 'Pal/Binaries/Win64/Mods/']
const besideGame = ['dwmapi.dll', 'UE4SS.dll', 'UE4SS-settings.ini'].map(f => 'Pal/Binaries/Win64/' + f)
const encoded = s => s.split('/').map(encodeURIComponent).join('/')
const object = x => x !== null && typeof x === 'object' && !Array.isArray(x)
const string = x => typeof x === 'string' && x.trim() !== '' && x === x.trim()
const slug = x => string(x) && /^[a-zA-Z0-9_-][a-zA-Z0-9_.-]*$/.test(x)
function check(ok, message) {
  if (!ok) throw new Error(message)
}

function relative(p) {
  check(string(p) && p.split('/').every(s => string(s) && !/[. ]$/.test(s)
    && !/[<>:"\\|?*\x00-\x1f]/.test(s)
    && !/^(con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[1-9¹²³]) *(?:\.|$)/i.test(s)), '잘못된 상대 경로 ' + p)
  return p
}
export function installPath(p) {
  check(besideGame.includes(relative(p)) || prefixes.some(prefix => p.startsWith(prefix)), '허용되지 않은 경로 ' + p)
  return p
}
function url(value, http = false) {
  check(string(value), 'URL 누락')
  const u = new URL(value)
  check((u.protocol === 'https:' || (http && u.protocol === 'http:')) && !u.username && !u.password, '잘못된 URL')
  return value
}
function validateInfo(server, links, notes) {
  check(object(server) && ['none','a2s','http'].includes(server.queryType), '서버 종류 오류')
  if (server.queryType === 'a2s') {
    check(string(server.host) && !/[\s/\\]/.test(server.host) && Number.isInteger(server.port)
      && server.port > 0 && server.port <= 65535, '서버 주소 오류')
  }
  if (server.queryType === 'http') url(server.url, true)
  check(object(links) && Object.keys(links).every(k => ['github','virusTotal'].includes(k)), '링크 형식 오류')
  for (const [key, value] of Object.entries(links)) {
    const domain = new URL(url(value)).hostname
    check(key === 'github' ? domain === 'github.com' : ['www.virustotal.com','virustotal.com'].includes(domain), '링크 도메인 오류')
  }
  check(Array.isArray(notes) && notes.every(n => object(n) && string(n.version) && string(n.summary)
    && string(n.date) && /^\d{4}-\d\d-\d\d$/.test(n.date) && Number.isFinite(Date.parse(n.date))
    && new Date(n.date).toISOString().startsWith(n.date)), '패치노트 형식 오류')
}
export function validateManifest(m) {
  check(object(m) && m.schemaVersion === 1 && string(m.version) && Array.isArray(m.files)
    && Array.isArray(m.removedPaths), '매니페스트 형식 오류')
  validateInfo(m.server, m.links, m.changelog)
  const seen = new Set()
  function unique(p) {
    const key = installPath(p).toLowerCase()
    check(!seen.has(key), '설치 경로 중복 ' + p)
    seen.add(key)
  }
  for (const file of m.files) {
    check(object(file) && string(file.name) && string(file.version) && Number.isSafeInteger(file.size)
      && file.size >= 0, '모드 정보 오류')
    unique(file.path)
  }
  m.removedPaths.forEach(unique)
  for (const f of [...m.files, m.cover]) {
    check(object(f) && string(f.sha256) && /^[a-f0-9]{64}$/.test(f.sha256), 'SHA-256 오류')
    url(f.url)
  }
  return m
}
export async function digest(stream) {
  const hash = createHash('sha256')
  let size = 0
  for await (const chunk of stream) {
    hash.update(chunk)
    size += chunk.byteLength
  }
  return { size, sha256: hash.digest('hex') }
}
export function downloadUrl(repo, ref, tag, source, size, releaseAsset) {
  if (size > limit || releaseAsset !== undefined) {
    const asset = releaseAsset ?? path.posix.basename(source)
    check(slug(tag) && slug(asset), 'Release 태그 또는 첨부 파일명 오류')
    return 'https://github.com/' + repo + '/releases/download/' + tag + '/' + asset
  }
  return 'https://raw.githubusercontent.com/' + repo + '/' + encoded(ref) + '/modpack/files/' + encoded(relative(source))
}
function local(root, file) {
  let full = root
  for (const part of relative(file).split('/')) {
    full = path.join(full, part)
    check(!fs.lstatSync(full).isSymbolicLink(), '연결된 파일은 사용할 수 없습니다.')
  }
  check(fs.statSync(full).isFile(), '파일이 아닙니다.')
  return full
}
export async function generate(root, env = {}) {
  const read = name => JSON.parse(fs.readFileSync(local(root, 'modpack/' + name + '.json'), 'utf8'))
  const pack = read('modpack')
  const changelog = read('changelog')
  const repo = env.GITHUB_REPOSITORY ?? pack.repository
  check(string(repo) && repo.split('/').length === 2 && repo.split('/').every(slug), '저장소 형식 오류')
  const ref = relative(env.GITHUB_SHA ?? pack.ref)
  const server = pack.server ?? { queryType: 'none' }
  const links = { github: 'https://github.com/' + repo, ...pack.links }
  validateInfo(server, links, changelog)
  check(Array.isArray(pack.files), 'files 배열 필요')
  const files = []
  for (const f of pack.files) {
    installPath(f.path)
    const tag = f.releaseTag ?? pack.releaseTag
    let info, url
    if (f.releaseAsset !== undefined && (!f.source || env.GITHUB_ACTIONS === 'true')) {
      url = downloadUrl(repo, ref, tag, '', 0, f.releaseAsset)
      const response = await fetch(url, { signal: AbortSignal.timeout(900000) })
      check(response.ok, 'Release 다운로드 실패 ' + response.status)
      info = await digest(response.body)
    } else {
      const source = relative(f.source)
      info = await digest(fs.createReadStream(local(root, 'modpack/files/' + source)))
      url = downloadUrl(repo, ref, tag, source, info.size, f.releaseAsset)
    }
    check(f.sha256 === undefined || f.sha256 === info.sha256, '올린 파일이 목록과 다릅니다 ' + f.path)
    files.push({ name: f.name, version: f.version, path: f.path, url, ...info })
  }
  check(string(pack.cover) && (pack.cover === 'assets/cover.jpg' || pack.cover.startsWith('modpack/'))
    && /\.(jpe?g|png|webp)$/i.test(pack.cover), '대문 경로 오류')
  const img = await digest(fs.createReadStream(local(root, pack.cover)))
  check(img.size > 0 && img.size <= 16 * 1024 * 1024, '대문 크기 오류')
  const cover = { sha256: img.sha256, url: 'https://raw.githubusercontent.com/' + repo + '/' + encoded(ref) + '/' + encoded(pack.cover) }
  return validateManifest({ schemaVersion: 1, version: pack.version, files, removedPaths: pack.removedPaths ?? [],
    server, links, cover, changelog })
}

if (process.argv[1] && path.resolve(process.argv[1]) === import.meta.filename) {
  const root = path.resolve(import.meta.dirname, '..')
  const manifest = await generate(root, process.env)
  fs.mkdirSync(path.join(root, 'dist'), { recursive: true })
  fs.writeFileSync(path.join(root, 'dist/manifest.json'), JSON.stringify(manifest, null, 2) + '\n')
  console.log('dist/manifest.json 생성 완료 · 모드 파일 ' + manifest.files.length + '개')
}
