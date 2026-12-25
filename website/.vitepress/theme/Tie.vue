<script setup lang="ts">
// Shows what one struct turns into, with cords from the selected constraint to
// each place it ends up. The contents are checked by website/src/lib.rs.
import { nextTick, onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue'
import demo from './demo.json'

type Tie = 'name' | 'age'
type Line = { text: string; tie?: Tie }

const selected = ref<Tie>('name')

const source: Line[] = [
  { text: '#[model]' },
  { text: 'struct User {' },
  { text: '    #[t(min_length = 3)]', tie: 'name' },
  { text: '    name: String,', tie: 'name' },
  { text: '    #[t(minimum = 18)]', tie: 'age' },
  { text: '    age: u8,', tie: 'age' },
  { text: '}' },
]

const errors: Line[] = demo.response.map((issue) => ({
  text: `${issue.path}  ${issue.message}`,
  tie: issue.path.slice(1) as Tie,
}))
const { name, age } = demo.schema
const schema: Line[] = [
  { text: `"name": { "type": "${name.type}",`, tie: 'name' },
  { text: `          "minLength": ${name.minLength} }`, tie: 'name' },
  { text: `"age":  { "type": "${age.type}",`, tie: 'age' },
  { text: `          "minimum": ${age.minimum}, "maximum": ${age.maximum} }`, tie: 'age' },
]
const types: Line[] = demo.client.split('\n').map((line) => {
  const text = line.slice(2)
  const tie = /^\s+(name|age):/.exec(text)?.[1] as Tie | undefined
  return tie ? { text, tie } : { text }
})

const outputs = [
  { title: 'A bad request gets', note: '422', lines: errors },
  { title: 'The documentation says', note: 'OpenAPI', lines: schema },
  { title: 'Your frontend knows', note: 'TypeScript', lines: types },
]

const root = useTemplateRef<HTMLElement>('root')
const cords = ref<string[]>([])

/** Draws a cord from the struct to the first tied line of each output. */
function draw() {
  const element = root.value
  if (!element) return
  const box = element.getBoundingClientRect()
  const from = element.querySelector(`.source [data-tie="${selected.value}"]`)
  const ends = element.querySelectorAll(`.output [data-tie="${selected.value}"].first`)
  if (!from) return
  const a = from.getBoundingClientRect()
  const x = a.right - box.left
  const y = a.bottom - box.top
  cords.value = [...ends].map((end) => {
    const b = end.getBoundingClientRect()
    const [toX, toY] = [b.left - box.left, b.top + b.height / 2 - box.top]
    const bend = Math.max((toX - x) * 0.55, 20)
    // Stacked on small screens, where the highlight alone has to do.
    return toX > x ? `M${x} ${y}C${x + bend} ${y} ${toX - bend} ${toY} ${toX} ${toY}` : ''
  })
}

async function select(tie: Tie | undefined) {
  if (!tie) return
  selected.value = tie
  await nextTick()
  draw()
}

let observer: ResizeObserver | undefined
onMounted(() => {
  observer = new ResizeObserver(draw)
  observer.observe(root.value!)
  void document.fonts?.ready.then(draw)
})
onBeforeUnmount(() => observer?.disconnect())

const isFirst = (lines: Line[], index: number) =>
  lines.findIndex((line) => line.tie === lines[index].tie) === index
</script>

<template>
  <div ref="root" class="tie">
    <svg aria-hidden="true">
      <defs>
        <linearGradient id="cord" x1="0" x2="1">
          <stop offset="0" stop-color="var(--eel-violet)" />
          <stop offset="0.5" stop-color="var(--eel-pink)" />
          <stop offset="1" stop-color="var(--eel-coral)" />
        </linearGradient>
      </defs>
      <path v-for="(cord, i) in cords" :key="`${selected}${i}`" :d="cord" />
    </svg>

    <div class="source">
      <p class="caption">You write</p>
      <pre><code><span
        v-for="(line, i) in source"
        :key="i"
        class="line"
        :class="{ active: line.tie === selected, tied: line.tie }"
        :data-tie="line.tie"
        @pointerenter="select(line.tie)"
        @click="select(line.tie)"
      >{{ line.text }}</span></code></pre>
      <div class="choose" role="group" aria-label="Follow a field">
        <button
          v-for="tie in ['name', 'age'] as const"
          :key="tie"
          type="button"
          :aria-pressed="selected === tie"
          @click="select(tie)"
        >
          Follow {{ tie }}
        </button>
      </div>
    </div>

    <div class="outputs">
      <div v-for="output in outputs" :key="output.note" class="output">
        <p class="caption">{{ output.title }} <span>{{ output.note }}</span></p>
        <pre><code><span
          v-for="(line, i) in output.lines"
          :key="i"
          class="line"
          :class="{ active: line.tie === selected, tied: line.tie, first: line.tie && isFirst(output.lines, i) }"
          :data-tie="line.tie"
          @pointerenter="select(line.tie)"
          @click="select(line.tie)"
        >{{ line.text }}</span></code></pre>
      </div>
    </div>
  </div>
</template>

<style scoped>
.tie {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 5fr) minmax(0, 7fr);
  gap: clamp(3rem, 9vw, 8rem);
  align-items: center;
}
svg {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  overflow: visible;
  pointer-events: none;
}
path {
  fill: none;
  stroke: url(#cord);
  stroke-width: 5;
  stroke-linecap: round;
  animation: pull 0.45s ease-out;
}
@keyframes pull {
  to {
    clip-path: inset(-10px);
  }
  from {
    clip-path: inset(-10px 100% -10px -10px);
  }
}
.caption {
  margin: 0 0 0.4rem;
  font-weight: 700;
  color: var(--vp-c-text-2);
}
.caption span {
  font-weight: 500;
  color: var(--vp-c-text-3);
}
.outputs {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1.5rem;
}
pre {
  margin: 0;
  padding: 0.9rem 0;
  overflow-x: auto;
  border-radius: 14px;
  background: var(--vp-code-block-bg);
  font-family: var(--vp-font-family-mono);
  font-size: 0.84rem;
  font-variant-ligatures: none;
  line-height: 1.75;
}
.source pre {
  font-size: clamp(0.9rem, 1.35vw, 1.1rem);
}
code {
  display: block;
  width: max-content;
  min-width: 100%;
}
.line {
  display: block;
  padding: 0 1.1rem;
  color: var(--vp-c-text-3);
  transition: color 0.2s, background-color 0.2s;
}
.line.tied {
  cursor: pointer;
}
.line.active {
  color: var(--vp-c-text-1);
  background: var(--vp-c-brand-soft);
}
.choose {
  display: flex;
  gap: 0.5rem;
  margin-top: 1rem;
}
.choose button {
  padding: 0.4rem 0.95rem;
  border: 2px solid var(--vp-c-divider);
  border-radius: 999px;
  font-weight: 700;
  color: var(--vp-c-text-2);
}
.choose button[aria-pressed='true'] {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}
@media (max-width: 860px) {
  .tie {
    grid-template-columns: minmax(0, 1fr);
    gap: 1.75rem;
  }
  svg {
    display: none;
  }
}
@media (prefers-reduced-motion: reduce) {
  path {
    animation: none;
  }
  .line {
    transition: none;
  }
}
</style>
