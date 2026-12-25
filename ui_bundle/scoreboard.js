/** 积分榜仅读取本次投影中的公开分数。并列时保留座次顺序。 */
'use strict'
const main = document.querySelector('main')
const rows = document.getElementById('rows')

function add(parent, tag, value) {
  const element = document.createElement(tag)
  if (value != null) element.textContent = value
  parent.append(element)
  return element
}

function show(view) {
  const { seats, score_to_win: goal, winner_id: winner } = view.public_state
  const names = new Map(view.players.map(p => [p.actor_id, p.display_name]))
  document.querySelector('h1').textContent = winner ? '最终排名' : '积分榜'
  document.getElementById('goal').textContent = '目标 ' + goal + ' 分'
  const ranked = [...seats].sort((a, b) => b.score - a.score)
  if (!winner && ranked.length) {
    document.getElementById('goal').textContent += ' · 领先者还差 ' + Math.max(0, goal - ranked[0].score) + ' 分'
  }
  const list = document.createDocumentFragment()
  let rank = 0
  ranked.forEach(({ actor_id: id, score }, index) => {
    if (!index || ranked[index - 1].score !== score) rank = index + 1
    const row = add(list, 'li')
    const name = names.get(id) || id
    if (id === winner) row.className = 'winner'
    else if (rank === 1 && score > 0) row.className = 'leader'
    add(row, 'span', rank)
    add(row, 'b', name).title = name
    add(row, 'strong', score + ' 分')
    const bar = add(row, 'progress')
    bar.max = goal
    bar.value = Math.min(score, goal)
    bar.setAttribute('aria-label', name + ' 的积分进度')
  })
  rows.replaceChildren(list)
}

window.addEventListener('message', ({ source, data }) => {
  if (source === parent && data?.type === 'view_sync' && data.view?.public_state) show(data.view)
})

// 只测内容和顶部避让区，防止宿主调整 iframe 高度时反复撑高。
new ResizeObserver(() => {
  const height = Math.ceil(main.getBoundingClientRect().bottom + window.scrollY)
  parent.postMessage({ type: 'resize', height }, '*')
}).observe(document.body)
parent.postMessage({ type: 'ready' }, '*')
