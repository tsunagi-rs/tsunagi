<script setup lang="ts">
const steps = [
  { name: 'on_request', hook: true },
  { name: 'routing' },
  { name: 'body' },
  { name: 'on_transform, derive', hook: true },
  { name: 'validation' },
  { name: 'on_before_handle, resolve', hook: true },
  { name: 'handler', main: true },
  { name: 'on_after_handle', hook: true },
  { name: 'map_response', hook: true },
  { name: 'response' },
  { name: 'on_after_response', hook: true },
]
</script>

<template>
  <figure class="lifecycle">
    <ol>
      <li v-for="step in steps" :key="step.name" :class="{ hook: step.hook, main: step.main }">
        <code v-if="step.hook">{{ step.name }}</code>
        <span v-else>{{ step.name }}</span>
      </li>
    </ol>
    <figcaption>
      Filled knots are hooks. A failure at any point leads to <code>on_error</code>.
    </figcaption>
  </figure>
</template>

<style scoped>
.lifecycle {
  margin: 1.5rem 0;
}
ol {
  list-style: none;
  margin: 0;
  padding: 0;
}
li {
  position: relative;
  margin: 0;
  padding: 0.28rem 0 0.28rem 2rem;
  color: var(--vp-c-text-2);
}
/* The cord, with a knot for each step. */
li::before {
  content: '';
  position: absolute;
  left: 7px;
  top: 0;
  bottom: 0;
  width: 4px;
  background: var(--eel-pink);
}
li:nth-child(-n + 4)::before {
  background: var(--eel-violet);
}
li:nth-child(n + 8)::before {
  background: var(--eel-coral);
}
li:first-child::before {
  top: 50%;
}
li:last-child::before {
  bottom: 50%;
}
li::after {
  content: '';
  position: absolute;
  left: 2px;
  top: 50%;
  width: 14px;
  height: 14px;
  translate: 0 -50%;
  border-radius: 50%;
  border: 3px solid var(--eel-pink);
  background: var(--vp-c-bg);
}
li:nth-child(-n + 4)::after {
  border-color: var(--eel-violet);
}
li:nth-child(n + 8)::after {
  border-color: var(--eel-coral);
}
li.hook:nth-child(-n + 4)::after {
  background: var(--eel-violet);
}
li.hook::after {
  background: var(--eel-pink);
}
li.hook:nth-child(n + 8)::after {
  background: var(--eel-coral);
}
li.main {
  font-weight: 800;
  color: var(--vp-c-text-1);
}
figcaption {
  margin-top: 0.75rem;
  font-size: 0.9rem;
  color: var(--vp-c-text-2);
}
</style>
