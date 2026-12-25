import '@fontsource-variable/nunito'
import '@fontsource-variable/jetbrains-mono'
import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme-without-fonts'
import Lifecycle from './Lifecycle.vue'
import './style.css'

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('Lifecycle', Lifecycle)
  },
} satisfies Theme
