import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import router from './router'
import './style.css'
// Each theme's skin is scoped to its own [data-theme], so loading every skin
// costs the others nothing (#305).
import './themes/shared.css'
import './themes/workshop/skin.css'
import { installThemeBehaviours } from './themes/registry'
import { applyMotion } from './utils/motion'

applyMotion()
installThemeBehaviours()

const app = createApp(App)

app.use(createPinia())
app.use(router)

app.mount('#app')
