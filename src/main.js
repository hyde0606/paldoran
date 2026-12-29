import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'

const $ = selector => document.querySelector(selector)
const modal = $('dialog')
const native = isTauri()
const call = (name, args) => native ? invoke(name, args) : Promise.resolve(null)
let info = { changelog: [], links: {} }
let busy = false
let pending = false
let noticeTimer
let coverRequest = 0

function notify(message) {
  const target = modal.open ? $('#feedback') : $('#notice')
  target.textContent = message
  target.hidden = !message
  if (!modal.open) {
    clearTimeout(noticeTimer)
    noticeTimer = setTimeout(() => { target.hidden = true }, 5600)
  }
}

function render() {
  $('#update').hidden = busy || !pending
  $('#play span').textContent = pending ? '업데이트 후 게임 실행' : '게임 실행'
  for (const id of ['#choose', '#play', '#repair']) $(id).disabled = busy
  document.querySelectorAll('[data-link]').forEach(el => {
    el.hidden = !info.links[el.dataset.link]
  })
}

function progress({ label, percent }) {
  if (!busy) return
  const bar = $('progress')
  bar.hidden = $('#activity').hidden = false
  if (percent == null) bar.removeAttribute('value')
  else bar.value = percent
  $('#activity').textContent = percent == null ? label : label + ' · ' + percent + '%'
}

async function run(work) {
  if (busy) return
  busy = true
  notify('')
  render()
  try {
    await work()
  } catch (error) {
    notify(String(error))
  } finally {
    busy = false
    $('progress').hidden = $('#activity').hidden = true
    render()
  }
}

function empty(message) {
  const p = document.createElement('p')
  p.textContent = message
  $('#list').replaceChildren(p)
}

function row(title, meta, summary) {
  const article = document.createElement('article')
  const head = document.createElement('div')
  const name = document.createElement('strong')
  const detail = document.createElement('span')
  name.textContent = title
  detail.textContent = meta
  head.append(name, detail)
  article.append(head)
  if (summary) {
    const body = document.createElement('p')
    body.textContent = summary
    article.append(body)
  }
  $('#list').append(article)
}

function history() {
  $('#list').replaceChildren()
  if (!info.changelog.length) return empty('아직 업데이트 내역이 없습니다.')
  const notes = [...info.changelog].sort((a, b) =>
    b.date.localeCompare(a.date) || b.version.localeCompare(a.version, 'ko', { numeric: true }))
  for (const n of notes) row(n.version, n.date, n.summary)
}

async function mods() {
  const list = await call('installed') ?? []
  if (!modal.open || modal.dataset.page !== 'mods') return
  $('#list').replaceChildren()
  if (!list.length) return empty('런처로 설치한 모드가 없습니다.')
  for (const m of list) row(m.name, m.version)
}

function show(page) {
  const [title, icon] = {
    settings: ['설정', 'gear'], history: ['업데이트 내역', 'page'], mods: ['설치된 모드', 'stack']
  }[page]
  modal.dataset.page = page
  $('#heading').textContent = title
  $('#modal-icon').setAttribute('href', '#' + icon)
  $('#feedback').hidden = $('#notice').hidden = true
  $('#preferences').hidden = page !== 'settings'
  $('#list').hidden = page === 'settings'
  $('#list').replaceChildren()
  modal.showModal()
  if (page === 'history') history()
  if (page === 'mods') mods().catch(e => notify(String(e)))
}

for (const page of ['settings', 'history', 'mods']) $('#' + page).onclick = () => show(page)
$('#dismiss').onclick = () => modal.close()
modal.onclick = event => {
  if (event.target === modal) {
    const rect = modal.getBoundingClientRect()
    if (event.clientX < rect.left || event.clientX > rect.right ||
        event.clientY < rect.top || event.clientY > rect.bottom) modal.close()
  }
}
$('#close').onclick = () => native && getCurrentWindow().close()
$('#minimize').onclick = () => native && getCurrentWindow().minimize()
for (const button of document.querySelectorAll('[data-link]')) {
  button.onclick = () => call('open_link', { kind: button.dataset.link }).catch(e => notify(String(e)))
}

async function cover(update) {
  const id = ++coverRequest
  try {
    const src = await call('load_cover', { update })
    if (!src) return
    const img = new Image()
    img.src = src
    await img.decode()
    if (id === coverRequest) $('#cover').src = src
  } catch { /* 기본 이미지나 기존 캐시 유지 */ }
}
const cached = native ? cover(false) : Promise.resolve()

async function status() {
  const s = await call('server_status').catch(() => null)
  $('#status').classList.toggle('online', !!s?.online)
  $('#status').textContent = s?.online
    ? '서버: 온라인 · ' + s.players + '/' + s.maxPlayers + '명' : '서버: 오프라인'
}

async function folder(choose) {
  const path = await call('game_dir', { choose })
  $('#folder').title = $('#folder').value = path || ''
  $('#folder').scrollLeft = $('#folder').scrollWidth
}

async function refresh() {
  info = await call('refresh') ?? info
  if (modal.open && modal.dataset.page === 'history') history()
  status()
  if (info.connected) cached.then(() => cover(true))
  render()
}

async function sync(apply) {
  if (!info.connected) return
  progress({ label: '모드 검사 중' })
  pending = await call('synchronize', { apply })
  if (modal.open && modal.dataset.page === 'mods') await mods()
}

$('#choose').onclick = () => run(async () => {
  await folder(true)
  await sync(false)
})
$('#repair').onclick = () => run(async () => {
  if (!$('#folder').value) return notify('팰월드 폴더를 선택하세요.')
  modal.close()
  progress({ label: '업데이트 확인 중' })
  await refresh()
  if (!info.connected) {
    show('settings')
    return notify(info.configured ? '업데이트 정보를 받을 수 없습니다.' : '배포 저장소가 연결되지 않았습니다.')
  }
  pending = true
  await sync(true)
  notify('모드 파일 검사를 마쳤습니다.')
})
$('#play').onclick = () => run(async () => {
  if (pending) {
    if (!$('#folder').value) {
      show('settings')
      return notify('팰월드 폴더를 선택하세요.')
    }
    await sync(true)
    if (!info.connected) throw new Error('업데이트 정보를 받을 수 없습니다.')
  }
  await call('launch')
})

if (native) {
  run(async () => {
    await listen('progress', e => progress(e.payload))
    progress({ label: '업데이트 확인 중' })
    await Promise.all([refresh(), folder(false)])
    if (info.connected) {
      pending = true
      await sync(false)
    } else if (info.configured) notify('오프라인 상태로 실행합니다.')
  })
  setInterval(status, 60000)
}
