import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'

const $ = selector => document.querySelector(selector)
const modal = $('dialog')
const native = isTauri()
const call = (name, args) => native ? invoke(name, args) : Promise.resolve(window.preview?.(name, args) ?? null)
let info = { changelog: [], links: {} }
let busy = false
let pending = false
let noticeTimer
let coverRequest = 0
let plan = null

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
  for (const id of ['#choose', '#play', '#repair', '#publish']) $(id).disabled = busy
  $('#publish').hidden = !info.publisher
  $('#repair').hidden = !!info.publisher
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
    settings: ['설정', 'gear'], history: ['업데이트 내역', 'page'], mods: ['설치된 모드', 'stack'], publish: ['모드 동기화', 'sync']
  }[page]
  modal.dataset.page = page
  $('#heading').textContent = title
  $('#modal-icon').setAttribute('href', '#' + icon)
  $('#feedback').hidden = $('#notice').hidden = true
  $('#preferences').hidden = page !== 'settings'
  $('#upload').hidden = page !== 'publish'
  $('#list').hidden = page === 'settings'
  $('#list').replaceChildren()
  modal.showModal()
  if (page === 'history') history()
  if (page === 'mods') mods().catch(e => notify(String(e)))
}

for (const page of ['settings', 'history', 'mods']) $('#' + page).onclick = () => show(page)
$('#dismiss').onclick = () => modal.close()
modal.onclick = event => {
  // 고르던 내용이 사라지지 않게 동기화 창은 닫기 버튼으로만 닫는다.
  if (event.target === modal && modal.dataset.page !== 'publish') {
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

const labels = { added: '추가', changed: '변경', removed: '삭제' }
const size = n => n >= 1048576 ? (n / 1048576).toFixed(1) + ' MB' : Math.max(1, Math.round(n / 1024)) + ' KB'
const picked = () => [...document.querySelectorAll('#list input:checked')].map(box => plan.items[box.value])

function review() {
  const list = picked()
  const removed = list.filter(i => i.change === 'removed').length
  $('#apply').textContent = list.length ? list.length + '개 동기화' : '동기화할 모드를 골라 주세요'
  $('#apply').disabled = !list.length
  $('#caution').hidden = !removed && !plan.allMissing
  $('#caution').textContent = plan.allMissing && !removed
    ? '배포한 모드가 폴더에 하나도 없습니다. 팰월드 폴더가 맞는지 확인하세요.'
    : '모드 ' + removed + '개가 참가자 폴더에서도 지워집니다. 세이브에 영향을 줄 수 있습니다.'
}

function choices() {
  show('publish')
  $('#upload').hidden = !plan.items.length
  if (!plan.items.length) return empty('바뀐 모드가 없습니다. 참가자와 같은 상태입니다.')
  $('#list').replaceChildren(...plan.items.map((item, i) => {
    const label = document.createElement('label')
    const box = document.createElement('input')
    const chip = document.createElement('b')
    const name = document.createElement('strong')
    const detail = document.createElement('span')
    label.className = 'choice'
    box.type = 'checkbox'
    box.value = i
    box.checked = !item.excluded && !(plan.allMissing && item.change === 'removed')
    box.onchange = review
    chip.className = item.change
    chip.textContent = labels[item.change]
    name.textContent = item.name
    detail.textContent = item.change === 'removed' ? '—' : size(item.size)
    label.append(box, chip, name, detail)
    return label
  }))
  review()
}

$('#publish').onclick = () => run(async () => {
  if (!$('#folder').value) {
    show('settings')
    return notify('팰월드 폴더를 선택하세요.')
  }
  plan = await call('publish_plan')
  choices()
})
$('#apply').onclick = () => {
  const ids = picked().map(i => i.id)
  const now = new Date()
  const date = [now.getFullYear(), now.getMonth() + 1, now.getDate()].map(n => String(n).padStart(2, '0')).join('-')
  modal.close()
  run(async () => {
    const live = await call('publish_apply', { signature: plan.signature, ids, date })
    await refresh()
    notify(live ? '동기화했습니다. 참가자는 런처를 다시 열면 받습니다.'
      : '모드는 올렸습니다. 참가자가 받기까지 몇 분 더 걸릴 수 있습니다.')
  })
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
} else if (window.preview) run(() => Promise.all([refresh(), folder(false)]))
