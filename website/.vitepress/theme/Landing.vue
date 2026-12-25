<script setup lang="ts">
import { ref } from 'vue'
import { withBase } from 'vitepress'
import Tie from './Tie.vue'
import demo from './demo.json'

const command = 'cargo add tsunagi-web'
const copied = ref(false)
async function copy() {
  await navigator.clipboard.writeText(command)
  copied.value = true
  setTimeout(() => (copied.value = false), 1500)
}
</script>

<template>
  <main class="landing vp-doc">
    <header>
      <div>
        <h1>Tie one type to&nbsp;everything.</h1>
        <p class="lead">
          tsunagi is a web framework for Rust. Describe your data as a struct and get parsing,
          validation, documentation and a typed client from it. Modelled after ElysiaJS.
        </p>
        <div class="actions">
          <a class="start" :href="withBase('/guide/getting-started')">Get started</a>
          <button type="button" class="install" @click="copy">
            <code>{{ command }}</code>
            <span aria-live="polite">{{ copied ? 'Copied' : 'Copy' }}</span>
          </button>
        </div>
      </div>
      <img :src="withBase('/logo.svg')" alt="" width="360" height="360" />
    </header>

    <section class="wide">
      <h2>Change it once, and it changes everywhere</h2>
      <p>Pick a field and follow it from your code to your users.</p>
      <Tie />
    </section>

    <section class="split">
      <div>
        <h2>Ask for what you need</h2>
        <p>
          Handlers are plain functions, sync or async. Their arguments say where the input comes
          from, and it is checked before your code runs.
        </p>
        <a :href="withBase('/guide/input')">All arguments</a>
      </div>
      <slot name="handlers" />
    </section>

    <section class="split">
      <div>
        <h2>Hooks that stay where they belong</h2>
        <p>
          Step in at every stage of a request, for a route, a group or the whole app. Values you
          compute on the way arrive in the handler, with their type.
        </p>
        <a :href="withBase('/guide/lifecycle')">The lifecycle</a>
      </div>
      <slot name="hooks" />
    </section>

    <section class="split">
      <div>
        <h2>Mistakes show up at the start</h2>
        <p>
          Forgot to register state? Mixed up a path? The app does not start and tells you all that is
          wrong, instead of failing with the first unlucky request.
        </p>
        <a :href="withBase('/guide/testing#does-it-start')">Check it in a test</a>
      </div>
      <pre class="terminal"><code>{{ demo.mistakes }}</code></pre>
    </section>

    <section class="split">
      <div>
        <h2>A chat in a few lines</h2>
        <p>
          WebSockets have typed messages, too, and topics to connect clients with each other. If only
          the server talks, there are server-sent events.
        </p>
        <a :href="withBase('/guide/websockets')">WebSockets</a>
      </div>
      <slot name="socket" />
    </section>

    <section class="split">
      <div>
        <h2>Your frontend is in on it</h2>
        <p>
          tsunagi writes a TypeScript client for your API, as one file without dependencies. Rename a
          field in Rust, and TypeScript tells you what to change.
        </p>
        <a :href="withBase('/guide/client')">The client</a>
      </div>
      <slot name="client" />
    </section>

    <footer>
      <div>
        <h2>Tie the knot</h2>
        <p>
          <span lang="ja">繋ぎ</span> <i>(tsunagi)</i> means a tie. That there is an <i>unagi</i>, an
          eel, in the name is a happy accident.
        </p>
        <div class="actions">
          <a class="start" :href="withBase('/guide/getting-started')">Get started</a>
          <a :href="withBase('/guide/from-elysia')">Coming from Elysia?</a>
        </div>
      </div>
      <p class="legal">
        MIT licensed. Independent of ElysiaJS.
        <a href="https://github.com/tsunagi-rs/tsunagi">GitHub</a>
        <a href="https://crates.io/crates/tsunagi-web">crates.io</a>
        <a href="https://docs.rs/tsunagi-web">docs.rs</a>
      </p>
    </footer>
  </main>
</template>

<style scoped>
.landing {
  max-width: 1200px;
  margin: 0 auto;
  padding: 0 clamp(1.25rem, 4vw, 3rem);
}
.landing h1,
.landing h2 {
  margin: 0;
  padding: 0;
  border: 0;
  font-weight: 900;
  letter-spacing: -0.03em;
  text-wrap: balance;
}
.landing h1 {
  font-size: clamp(2.7rem, 7vw, 5.25rem);
  line-height: 1;
}
.landing h2 {
  font-size: clamp(1.65rem, 3vw, 2.25rem);
  line-height: 1.12;
}
.landing p {
  margin: 0.9rem 0;
  max-width: 34rem;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}
header {
  display: grid;
  grid-template-columns: minmax(0, 1fr) clamp(220px, 28vw, 360px);
  gap: 3rem;
  align-items: center;
  padding: clamp(2.5rem, 7vw, 6rem) 0;
}
header img {
  width: 100%;
  height: auto;
}
.landing .lead {
  margin: 1.5rem 0 2rem;
  font-size: clamp(1.1rem, 1.6vw, 1.3rem);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 1rem 1.25rem;
  align-items: center;
}
.start {
  padding: 0.7rem 1.5rem;
  border-radius: 999px;
  background: #6542e6;
  color: #fff !important;
  font-weight: 800;
  text-decoration: none !important;
  transition: background-color 0.2s;
}
.start:hover {
  background: #5433cc;
}
.install {
  display: flex;
  gap: 0.6rem;
  align-items: baseline;
  padding: 0.7rem 0.9rem 0.7rem 1.25rem;
  border-radius: 999px;
  background: var(--vp-c-bg-soft);
  font-weight: 700;
  color: var(--vp-c-brand-1);
}
.install code {
  padding: 0;
  background: none;
  font-size: 0.92rem;
  color: var(--vp-c-text-1);
}
.install span {
  min-width: 3.2rem;
  text-align: center;
}
section {
  padding: clamp(2.5rem, 6vw, 4.5rem) 0;
}
.wide > :deep(.tie) {
  margin-top: 2rem;
}
.split {
  display: grid;
  grid-template-columns: minmax(0, 5fr) minmax(0, 8fr);
  gap: 1.5rem clamp(2rem, 5vw, 4rem);
  align-items: center;
}
.split :deep(div[class*='language-']) {
  margin: 0;
  border-radius: 14px;
}
.terminal {
  margin: 0;
  padding: 1.25rem 1.5rem;
  overflow-x: auto;
  border-radius: 14px;
  background: #1b1430;
  font-family: var(--vp-font-family-mono);
  font-size: 0.86rem;
  line-height: 1.7;
}
.terminal code {
  padding: 0;
  background: none;
  color: #ffc2a8;
  white-space: pre-wrap;
}
footer {
  padding: clamp(3rem, 7vw, 5.5rem) 0 2rem;
}
.landing .legal {
  display: flex;
  flex-wrap: wrap;
  gap: 0.25rem 1.25rem;
  max-width: none;
  margin-top: 4rem;
  font-size: 0.92rem;
}
@media (max-width: 860px) {
  header {
    grid-template-columns: minmax(0, 1fr);
    gap: 1.5rem;
  }
  header img {
    order: -1;
    width: 150px;
  }
  .split {
    grid-template-columns: minmax(0, 1fr);
  }
}
a:focus-visible,
button:focus-visible {
  outline: 3px solid var(--vp-c-brand-2);
  outline-offset: 3px;
}
</style>
