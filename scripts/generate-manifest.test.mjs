import test from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { tmpdir } from 'node:os'
import { digest, downloadUrl, installPath, generate, validateManifest } from './generate-manifest.mjs'

const dest = 'Pal/Content/Paks/~mods/'
const hash = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
test('분할 입력의 SHA-256과 용량', async () => {
  assert.deepEqual(await digest([Buffer.from('a'), Buffer.from('bc')]), { size: 3, sha256: hash })
})
test('100 MiB 경계와 Release 지정', () => {
  const url = (...a) => downloadUrl('abc/mods','main','mods-1','sub/a.pak', ...a)
  assert.equal(url(104857600), 'https://raw.githubusercontent.com/abc/mods/main/modpack/files/sub/a.pak')
  assert.equal(url(104857601), 'https://github.com/abc/mods/releases/download/mods-1/a.pak')
  assert.ok(url(3, 'custom.pak').endsWith('/releases/download/mods-1/custom.pak'))
})
test('허용 폴더와 Windows 경로 탈출 차단', () => {
  for (const p of ['C:/bad', '/a', '../a', 'Pal/Content/Paks/a.pak', 'Pal/Binaries/Win64/tbb.dll', dest,
    ...['../a','a/../x','x\\..\\y','C:x','AUX.txt','x.','x//y','x:ads','./x'].map(x => dest+x)])
    assert.throws(() => installPath(p), /경로/)
  for (const p of [dest+'가.pak','Pal/Binaries/Win64/ue4ss/Mods/a.lua','Pal/Binaries/Win64/Mods/a.dll',
    'Pal/Content/Paks/LogicMods/a.pak','Pal/Binaries/Win64/dwmapi.dll'])
    assert.equal(installPath(p), p)
})
test('샘플 생성과 스키마, 중복, 서버, 패치노트 검증', async t => {
  const root = fs.mkdtempSync(path.join(tmpdir(), 'nindoran-'))
  t.after(() => fs.rmSync(root, { recursive: true, force: true }))
  fs.mkdirSync(path.join(root,'modpack/files'), { recursive: true })
  const write = (file, data) => fs.writeFileSync(path.join(root, 'modpack', file), data)
  write('modpack.json', JSON.stringify({version:'1', repository:'a/b', ref:'main', cover:'modpack/cover.jpg',
    files:[{ name:'테스트', version:'2', source:'a b.pak', path:dest+'a.pak' }] }))
  write('changelog.json','[]')
  write('cover.jpg','abc')
  write('files/a b.pak','abc')
  const m = await generate(root)
  const f = m.files[0]
  assert.equal(f.sha256, hash)
  assert.equal(m.cover.sha256, hash)
  assert.ok(f.url.endsWith('/a%20b.pak'))
  for (const change of [{ version:'' }, {schemaVersion:2}, {server:{queryType:'a2s',host:'localhost',port:0}},
    {links:{github:'https://bad.example'}}, {changelog:[{version:'1',date:'2026-02-30',summary:'x'}]},
    {cover:{...m.cover,sha256:'bad'}}, {removedPaths:[dest+'A.pak']}, {removedPaths:['../bad']},
    ...[{size:-1},{url:'file:///x'},{sha256:'ABC'},{name:''}].map(x => ({files:[{...f,...x}]}))])
    assert.throws(() => validateManifest({...m,...change}))
})
