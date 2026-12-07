import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './tauri-host'
import { App } from './app.js'
import './index.css'

const container = document.getElementById('root')
if (container === null) {
  throw new Error('Root element is missing from index.html')
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
