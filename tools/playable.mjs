/** 从插件原牌面生成可出牌的金边版本，更新牌面后运行 node tools/playable.mjs。 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'

const root = new URL('../', import.meta.url)
const schema = new URL('ui_schema.json', root)
const source = readFileSync(schema, 'utf8')
const images = JSON.parse(source).assets.images
const faces = Object.keys(images).filter(key => /^(?:[rygb]_(?:[0-9]|skip|reverse|draw2)|wild4?)$/.test(key))
if (faces.length !== 54) throw new Error('原始牌面应为 54 种')

mkdirSync(new URL('assets/playable/', root), { recursive: true })
for (const key of faces) {
  const svg = readFileSync(new URL(images[key], root), 'utf8')
  const paper = svg.match(/fill="url\(#(paper_\w+)\)"/)?.[1]
  if (!paper) throw new Error(`找不到 ${key} 的纸张底色`)
  const skin = svg.replace(/<linearGradient id="paper_[^"]+"[^>]*>[\s\S]*?<\/linearGradient>/,
    `<linearGradient id="${paper}" x1="0" y1="0" x2="0.45" y2="1">
      <stop offset="0%" stop-color="#FFEE9C"/>
      <stop offset="35%" stop-color="#F7AA27"/>
      <stop offset="65%" stop-color="#FFE372"/>
      <stop offset="100%" stop-color="#D98A13"/>
    </linearGradient>`)
    .replace('</svg>', `  <rect x="16" y="16" width="328" height="508" rx="20" fill="none" stroke="#72400E" stroke-width="4"/>
  <rect x="4" y="4" width="352" height="532" rx="26" fill="none" stroke="#FFF3B0" stroke-width="4"/>
</svg>`)
  if (!skin.includes('#FFEE9C')) {
    throw new Error(`无法识别 ${key} 的外框`)
  }
  const path = `assets/playable/${key}.svg`
  writeFileSync(new URL(path, root), skin)
  images[`play_${key}`] = path
}
// 只更新素材映射，保留规则、动作与其他配置的排版。
const content = JSON.stringify(images, null, 2).replaceAll('\n', '\n    ')
const updated = source.replace(/("images": )\{[^{}]*\}/, (_, label) => label + content)
if (Object.keys(JSON.parse(updated).assets.images).length !== Object.keys(images).length) {
  throw new Error('无法更新图片清单')
}
writeFileSync(schema, updated)
